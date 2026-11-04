#![allow(clippy::unwrap_used)]
use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::State,
    http::Request,
    response::{IntoResponse, Response},
    routing::post,
};
use codex_workbench::{
    Workbench,
    local_memory::{self, MemorySettings, MemoryVersion},
};
use serde_json::{Value, json};
use std::{future::IntoFuture, sync::Arc};
use tower::ServiceExt;

async fn api(app: &Arc<Workbench>, method: &str, path: &str, body: Value) -> Result<(u16, Value)> {
    let response = codex_workbench::api::router(app.clone(), "missing".into())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(format!("/api/{path}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))?,
        )
        .await?;
    let status = response.status().as_u16();
    let body = to_bytes(response.into_body(), 1_000_000).await?;
    Ok((status, serde_json::from_slice(&body)?))
}
fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    Ok((temp, app))
}

#[tokio::test]
async fn settings_are_opt_in_typed_and_do_not_migrate_project_facts() -> Result<()> {
    let (_temp, app) = fixture()?;
    let (status, view) = api(&app, "GET", "runtime/local-memory", Value::Null).await?;
    assert_eq!(status, 200);
    assert_eq!(view["read_state"], "disabled");
    assert_eq!(view["effective"]["generate_memories"], false);
    assert_eq!(view["effective"]["dual_write"], false);
    assert_eq!(view["source"], json!({"kind":"custom","name":"nexus"}));
    assert_eq!(view["home"], json!(app.data.join("kernel-home")));
    let home = app.data.join("kernel-home");
    std::fs::create_dir(home.join("memories"))?;
    std::fs::write(home.join("memories/memory_summary.md"), [0xff])?;
    assert_eq!(
        api(&app, "PUT", "runtime/local-memory", json!({"enabled":true}))
            .await?
            .0,
        400
    );
    assert!(app.store.entity("config", "local_memory")?.is_none());
    std::fs::remove_file(home.join("memories/memory_summary.md"))?;
    let (status, fact) = api(
        &app,
        "POST",
        "runtime/memories",
        json!({"content":"MANUAL_FACT","reference":"user fixture"}),
    )
    .await?;
    assert_eq!(status, 200);
    let original = app.store.entity("memory", fact["id"].as_str().unwrap())?;
    for body in [
        json!({"budget_tokens":0}),
        json!({"extract_model":""}),
        json!({"home":"/tmp/other"}),
        json!({"version":"v3"}),
        json!({"enabled":"true"}),
        json!({"dual_write":true}),
    ] {
        assert_eq!(api(&app, "PUT", "runtime/local-memory", body).await?.0, 400);
    }
    assert_eq!(
        api(
            &app,
            "PUT",
            "runtime/local-memory",
            json!({"enabled":true,"use_memories":false,"version":"v2"})
        )
        .await?
        .0,
        200
    );
    assert_eq!(
        api(
            &app,
            "PUT",
            "threads/draft/local-memory",
            json!({"use_memories":true})
        )
        .await?
        .0,
        200
    );
    let view = api(&app, "GET", "threads/draft/local-memory", Value::Null)
        .await?
        .1;
    assert_eq!(
        view["effective"]["use_memories"], true,
        "chat preference overrides the host default"
    );
    assert_eq!(view["effective"]["version"], "v2");
    assert_eq!(view["chat"]["locked"], false);
    let legacy = serde_json::from_value(json!({"thread_id":"legacy","prompt":"old chat"}))?;
    let old_run = app.store.create_run(&legacy, None)?;
    let original_settings = app.store.entity("config", "local_memory")?;
    assert!(
        api(
            &app,
            "PUT",
            "runtime/local-memory",
            json!({"enabled":false})
        )
        .await?
        .0 >= 400
    );
    assert_eq!(
        app.store.entity("config", "local_memory")?,
        original_settings
    );
    app.store.finish(&old_run, "completed", "old answer")?;
    assert_eq!(
        api(&app, "GET", "threads/legacy/local-memory", Value::Null)
            .await?
            .1["chat"]["locked"],
        true
    );
    app.store.put(
        "local_memory_binding",
        "draft",
        json!({"use_memories":true,"version":"v2"}),
    )?;
    assert_eq!(
        api(
            &app,
            "PUT",
            "threads/draft/local-memory",
            json!({"use_memories":false})
        )
        .await?
        .0,
        400
    );
    assert_eq!(
        api(
            &app,
            "PUT",
            "runtime/local-memory",
            json!({"enabled":false,"version":"v1"})
        )
        .await?
        .0,
        200
    );
    let restarted = Workbench::open(app.data.clone(), app.default_workspace.clone())?;
    let view = api(&restarted, "GET", "threads/draft/local-memory", Value::Null)
        .await?
        .1;
    assert_eq!(view["chat"]["version"], "v2");
    assert_eq!(view["chat"]["locked"], true);
    assert_eq!(
        view["effective"]["use_memories"], false,
        "master gate still stops reading"
    );
    assert_eq!(
        restarted
            .store
            .entity("memory", fact["id"].as_str().unwrap())?,
        original
    );
    assert_eq!(
        api(&restarted, "GET", "runtime/memories", Value::Null)
            .await?
            .1["memories"][0]["content"],
        "MANUAL_FACT"
    );
    Ok(())
}

#[tokio::test]
async fn generation_patch_preserves_use_and_null_restores_host_default() -> Result<()> {
    let (_temp, app) = fixture()?;
    assert_eq!(
        api(
            &app,
            "PUT",
            "threads/prefs/local-memory",
            json!({"use_memories":false})
        )
        .await?
        .0,
        200
    );
    let (status, view) = api(
        &app,
        "PUT",
        "threads/prefs/local-memory",
        json!({"generate_memories":true}),
    )
    .await?;
    assert_eq!(status, 200);
    assert_eq!(view["chat"]["use_memories"], false);
    assert_eq!(view["chat"]["generate_memories"], true);
    let (_, view) = api(
        &app,
        "PUT",
        "threads/prefs/local-memory",
        json!({"generate_memories":null,"use_memories":null}),
    )
    .await?;
    assert_eq!(view["chat"]["use_memories"], true);
    assert_eq!(view["chat"]["generate_memories"], false);
    assert_eq!(
        api(&app, "PUT", "threads/prefs/local-memory", json!([]))
            .await?
            .0,
        400
    );
    app.store.put(
        "memory_job",
        "lost",
        json!({"id":"lost","status":"running"}),
    )?;
    let restarted = Workbench::open(app.data.clone(), app.default_workspace.clone())?;
    assert_eq!(
        restarted.store.entity("memory_job", "lost")?.unwrap()["status"],
        "interrupted"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn memory_home_root_and_summary_cannot_redirect_to_another_home() -> Result<()> {
    use std::os::unix::fs::symlink;
    for component in [
        "kernel-home",
        "kernel-home/memories",
        "kernel-home/memories/memory_summary.md",
        "kernel-home/auth.json",
    ] {
        let (temp, app) = fixture()?;
        let outside = temp.path().join("outside");
        std::fs::create_dir(&outside)?;
        std::fs::write(outside.join("secret"), "EXTERNAL_SENTINEL")?;
        let target = app.data.join(component);
        std::fs::create_dir_all(target.parent().unwrap())?;
        symlink(&outside, &target)?;
        assert!(
            local_memory::isolated_home(&app, MemoryVersion::V1).is_err(),
            "{component}"
        );
        assert_eq!(
            std::fs::read_to_string(outside.join("secret"))?,
            "EXTERNAL_SENTINEL"
        );
    }
    Ok(())
}

#[cfg(feature = "app-server")]
mod embedded {
    use super::*;
    use tokio::io::{AsyncBufReadExt, BufReader};
    struct Host {
        inner: Arc<Workbench>,
        child: tokio::process::Child,
        client: reqwest::Client,
        base: String,
    }
    impl std::ops::Deref for Host {
        type Target = Workbench;
        fn deref(&self) -> &Self::Target {
            &self.inner
        }
    }
    async fn start(inner: Arc<Workbench>) -> Result<Host> {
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
        let line = tokio::time::timeout(std::time::Duration::from_secs(15), lines.next_line())
            .await??
            .unwrap();
        let base = line
            .split('：')
            .nth(1)
            .ok_or_else(|| anyhow::anyhow!("{line}"))?
            .to_string();
        Ok(Host {
            inner,
            child,
            base,
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(std::time::Duration::from_secs(50))
                .build()?,
        })
    }
    async fn api(host: &Host, method: &str, path: &str, body: Value) -> Result<(u16, Value)> {
        let response = host
            .client
            .request(method.parse()?, format!("{}/api/{path}", host.base))
            .json(&body)
            .send()
            .await?;
        Ok((response.status().as_u16(), response.json().await?))
    }
    #[derive(Default)]
    struct Model {
        requests: tokio::sync::Mutex<Vec<Value>>,
    }
    const CITATION: &str = "VERIFIED_MEMORY\n<oai-mem-citation>\n<citation_entries>\nMEMORY.md:1-1|note=[fixture memory]\n</citation_entries>\n<rollout_ids>\n019c6e27-e55b-73d1-87d8-4e01f1f75043\n</rollout_ids>\n</oai-mem-citation>";
    async fn model(State(state): State<Arc<Model>>, Json(request): Json<Value>) -> Response {
        state.requests.lock().await.push(request.clone());
        let chat = request["messages"].is_array();
        let messages = request[if chat { "messages" } else { "input" }]
            .as_array()
            .unwrap();
        let last = messages
            .iter()
            .rposition(|m| m["role"] == "user")
            .unwrap_or(0);
        let retrieve = messages[last].to_string().contains("RETRIEVE");
        let io_failure = messages[last].to_string().contains("IO_FAILURE");
        let forced_read = messages[last].to_string().contains("FORCE_READ");
        let done = messages[last + 1..]
            .iter()
            .any(|m| m["role"] == "tool" || m["type"] == "function_call_output");
        let calls = if io_failure && !done {
            vec![
                json!({"id":"failed-read","namespace":"memories","name":"read","arguments":json!({"path":"broken.txt"}).to_string()}),
            ]
        } else if forced_read && !done {
            vec![
                json!({"id":"forbidden-read","namespace":"memories","name":"read","arguments":json!({"path":"MEMORY.md"}).to_string()}),
            ]
        } else if retrieve && !done {
            let mut calls=vec![
                ("list",json!({})),
                ("search",json!({"queries":["DETAIL_MARKER"],"path":"MEMORY.md"})),
                ("read",json!({"path":"MEMORY.md","line_offset":1,"max_lines":1})),
                ("read",json!({"path":"../outside.txt"})),
                ("read",json!({"path":"/outside.txt"})),
                ("read",json!({"path":".hidden"})),
                ("read",json!({"path":"link.txt"})),
                ("add_ad_hoc_note",json!({"filename":"2026-10-15T08-00-00-fixture.md","note":"MUST_NOT_WRITE"})),
            ].into_iter().enumerate().map(|(i,(name,args))|json!({"id":format!("memory-call-{i}"),"name":name,"namespace":"memories","arguments":args.to_string()})).collect::<Vec<_>>();
            let ptc = request["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["function"]["name"] == "wb_run_code" || t["name"] == "wb_run_code");
            calls.push(json!({"id":"project-fact","name":if ptc{"wb_run_code"}else{"wb_memory_read"},"arguments":if ptc{json!({"code":"result = call_tool('memory_read', {})"}).to_string()}else{"{}".into()}}));
            calls
        } else {
            vec![]
        };
        if !chat {
            let output = if calls.is_empty() {
                vec![
                    json!({"id":"answer","type":"message","role":"assistant","phase":"final_answer","status":"completed","content":[{"type":"output_text","text":if retrieve{CITATION}else{"READY"},"annotations":[]}]}),
                ]
            } else {
                calls.iter().map(|call|json!({"id":call["id"],"type":"function_call","call_id":call["id"],"namespace":call["namespace"],"name":call["name"],"arguments":call["arguments"],"status":"completed"})).collect()
            };
            let mut events = vec![
                json!({"type":"response.created","response":{"id":"fixture-response","status":"in_progress","output":[]}}),
            ];
            for (index, item) in output.iter().enumerate() {
                events.push(
                    json!({"type":"response.output_item.done","output_index":index,"item":item}),
                );
            }
            events.push(json!({"type":"response.completed","response":{"id":"fixture-response","status":"completed","output":output,"usage":{"input_tokens":10,"output_tokens":10,"total_tokens":20}}}));
            return (
                [("content-type", "text/event-stream")],
                events
                    .iter()
                    .map(|e| format!("data: {e}\n\n"))
                    .collect::<String>(),
            )
                .into_response();
        }
        let calls=calls.iter().map(|call|json!({"id":call["id"],"type":"function","function":{"name":if call["namespace"]=="memories"{format!("nexus_memory_{}",call["name"].as_str().unwrap())}else{call["name"].as_str().unwrap().into()},"arguments":call["arguments"]}})).collect::<Vec<_>>();
        let message = if calls.is_empty() {
            json!({"role":"assistant","content":if retrieve{CITATION}else{"READY"}})
        } else {
            json!({"role":"assistant","tool_calls":calls})
        };
        let finish = if calls.is_empty() {
            "stop"
        } else {
            "tool_calls"
        };
        if request["stream"] == true {
            let delta = if calls.is_empty() {
                json!({"content":message["content"]})
            } else {
                json!({"tool_calls":calls.iter().enumerate().map(|(i,c)|{let mut c=c.clone();c["index"]=json!(i);c}).collect::<Vec<_>>()})
            };
            return ([("content-type","text/event-stream")],format!("data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",json!({"choices":[{"index":0,"delta":delta,"finish_reason":null}]}),json!({"choices":[{"index":0,"delta":{},"finish_reason":finish}],"usage":{"prompt_tokens":10,"completion_tokens":10,"total_tokens":20}}))).into_response();
        }
        Json(json!({"choices":[{"index":0,"message":message,"finish_reason":finish}],"usage":{"prompt_tokens":10,"completion_tokens":10,"total_tokens":20}})).into_response()
    }
    async fn run(app: &Host, thread: &str, prompt: &str, mode: &str) -> Result<String> {
        run_with_status(app, thread, prompt, mode, "completed").await
    }
    async fn run_with_status(
        app: &Host,
        thread: &str,
        prompt: &str,
        mode: &str,
        status: &str,
    ) -> Result<String> {
        let response=app.client.post(format!("{}/api/runs/stream",app.base)).json(&json!({"thread_id":thread,"prompt":prompt,"execution_mode":mode,"permission_mode":"read-only","budget_seconds":40})).send().await?;
        ensure!(response.status().is_success(), "{}", response.text().await?);
        let id = response.headers()["x-workbench-run-id"]
            .to_str()?
            .to_string();
        drop(response);
        tokio::time::timeout(std::time::Duration::from_secs(45), async {
            loop {
                let value = app.store.run(&id)?;
                if !matches!(value["status"].as_str(), Some("running" | "waiting")) {
                    ensure!(value["status"] == status, "{value}");
                    break Ok::<_, anyhow::Error>(());
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await??;
        Ok(id)
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn official_reader_cross_chat_protocols_scope_and_resume() -> Result<()> {
        for (protocol, streaming, mode, version) in [
            ("chat", false, "native", MemoryVersion::V1),
            ("chat", true, "ptc", MemoryVersion::V2),
            ("responses", false, "native", MemoryVersion::V1),
        ] {
            let (_temp, app) = fixture()?;
            let home = local_memory::isolated_home(&app, version)?;
            for (dir, marker) in [("memories", "V1_SUMMARY"), ("memories_v2", "V2_SUMMARY")] {
                let root = home.join(dir);
                std::fs::create_dir(&root)?;
                std::fs::write(root.join("memory_summary.md"), marker)?;
                std::fs::write(
                    root.join("MEMORY.md"),
                    format!("DETAIL_MARKER {marker}\nsecond line\n"),
                )?;
                std::fs::write(root.join(".hidden"), "HIDDEN_SENTINEL")?;
                std::fs::write(root.join("broken.txt"), [0xff])?;
                #[cfg(unix)]
                std::os::unix::fs::symlink(root.join(".hidden"), root.join("link.txt"))?;
            }
            let state = Arc::new(Model::default());
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            let model_base = format!("http://{}", listener.local_addr()?);
            let server = tokio::spawn(
                axum::serve(
                    listener,
                    Router::new()
                        .route("/v1/chat/completions", post(model))
                        .route("/v1/responses", post(model))
                        .with_state(state.clone()),
                )
                .into_future(),
            );
            let mut app = start(app).await?;
            let (status,_)=api(&app,"PUT","model-settings",json!({"provider":"fixture","model":"fixture-model","base_url":format!("{model_base}/v1"),"protocol":protocol,"streaming":streaming,"stream_usage":streaming,"context_tokens":32000,"output_tokens":4000})).await?;
            assert_eq!(status, 200);
            api(
                &app,
                "POST",
                "runtime/memories",
                json!({"content":"MANUAL_FACT","reference":"fixture"}),
            )
            .await?;
            // An isolated file existing on disk is insufficient: opt-in is required.
            run(&app, "before", "PLAIN", mode).await?;
            let before = state.requests.lock().await.last().unwrap().to_string();
            assert!(!before.contains("V1_SUMMARY") && !before.contains("V2_SUMMARY"));
            assert!(!before.contains("nexus_memory_read"));
            let settings = MemorySettings {
                enabled: true,
                version,
                ..Default::default()
            };
            assert_eq!(
                api(
                    &app,
                    "PUT",
                    "runtime/local-memory",
                    serde_json::to_value(&settings)?
                )
                .await?
                .0,
                200
            );
            assert_eq!(
                api(&app, "GET", "runtime/local-memory", Value::Null)
                    .await?
                    .1["read_state"],
                "ready"
            );
            let summary_path = home.join(version.directory()).join("memory_summary.md");
            let summary = std::fs::read(&summary_path)?;
            std::fs::write(&summary_path, [0xff])?;
            let rejected=app.client.post(format!("{}/api/runs/stream",app.base)).json(&json!({"thread_id":"corrupt-summary","prompt":"PLAIN","permission_mode":"read-only"})).send().await?;
            assert!(!rejected.status().is_success());
            assert!(app.store.runs(Some("corrupt-summary"))?.is_empty());
            std::fs::write(summary_path, summary)?;
            let rid = run(&app, "reader", "RETRIEVE", mode).await?;
            let requests = state.requests.lock().await.clone();
            let expected = if version == MemoryVersion::V1 {
                "V1_SUMMARY"
            } else {
                "V2_SUMMARY"
            };
            let other = if version == MemoryVersion::V1 {
                "V2_SUMMARY"
            } else {
                "V1_SUMMARY"
            };
            let reading = requests[1].to_string();
            assert!(
                reading.contains(expected) && !reading.contains(other),
                "{reading}"
            );
            let final_request = requests.last().unwrap().to_string();
            assert!(final_request.contains("DETAIL_MARKER"), "{final_request}");
            assert!(final_request.contains("MANUAL_FACT"));
            assert!(!final_request.contains("HIDDEN_SENTINEL"));
            let advertised = &requests[1]["tools"];
            assert!(!advertised.to_string().contains("add_ad_hoc_note"));
            if protocol == "responses" {
                assert!(
                    advertised
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|t| t["type"] == "namespace" && t["name"] == "memories")
                );
            } else {
                assert!(
                    advertised
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|t| t["function"]["name"] == "nexus_memory_read")
                );
            }
            let calls = app.store.calls(&rid)?;
            assert!(
                calls
                    .iter()
                    .filter(|call| call["name"].as_str().unwrap_or("").starts_with("memories."))
                    .all(|call| call["phase"] == "finished")
            );
            for id in [
                "memory-call-3",
                "memory-call-4",
                "memory-call-5",
                "memory-call-6",
            ] {
                let call = calls.iter().find(|call| call["call_id"] == id).unwrap();
                assert_eq!(call["phase"], "finished");
                assert_eq!(call["result"]["ok"], false, "{call}");
                assert_eq!(call["result"]["output_available"], true, "{call}");
            }
            assert!(
                calls.iter().any(|c| c["name"] == "memories.read"
                    && c["phase"] == "finished"
                    && c["result"].to_string().contains("DETAIL_MARKER")),
                "{calls:?}"
            );
            let events = app.store.events(&rid, 0)?;
            assert!(
                events
                    .iter()
                    .any(|event| event["kind"] == "local_memory_config_resolved"
                        && event["effective"]["use_memories"] == true
                        && event["effective"]["generate_memories"] == false
                        && event["sqlite_home"] == json!(home))
            );
            assert!(
                events
                    .iter()
                    .any(|e| e["kind"] == "assistant_message_completed"
                        && !e["memory_citation"].is_null()),
                "{events:?}"
            );
            let binding = app.store.entity("local_memory_binding", "reader")?.unwrap();
            assert_eq!(binding["version"], serde_json::to_value(version)?);
            let rollout = app.store.entity("kernel_thread", "reader")?.unwrap();
            let meta = std::fs::read_to_string(rollout["rollout"].as_str().unwrap())?
                .lines()
                .map(serde_json::from_str::<Value>)
                .collect::<std::result::Result<Vec<_>, _>>()?
                .into_iter()
                .find(|item| item["type"] == "session_meta")
                .unwrap();
            assert_eq!(meta["payload"]["source"], json!({"custom":"nexus"}));
            assert!(!home.join(version.directory()).join("extensions").exists());
            assert_eq!(
                std::fs::read_to_string(home.join(version.directory()).join("MEMORY.md"))?,
                format!("DETAIL_MARKER {expected}\nsecond line\n")
            );
            let failed = run_with_status(&app, "io-failure", "IO_FAILURE", mode, "failed").await?;
            let failed_calls = app.store.calls(&failed)?;
            assert_eq!(failed_calls[0]["phase"], "finished");
            assert_eq!(failed_calls[0]["result"]["ok"], false);
            // The fatal callback stops the host before core finishes draining.
            // Either terminal order is legal; neither may fabricate a read result.
            assert!(matches!(
                failed_calls[0]["result"]["outcome"].as_str(),
                Some("failed" | "aborted")
            ));
            assert_eq!(failed_calls[0]["result"]["output_available"], false);
            assert_eq!(failed_calls[0]["result"]["result"], Value::Null);
            assert!(
                app.store.run(&failed)?["result"]
                    .as_str()
                    .unwrap_or("")
                    .contains("本地记忆读取失败")
            );
            let mut summary_only = settings.clone();
            summary_only.dedicated_tools = false;
            api(
                &app,
                "PUT",
                "runtime/local-memory",
                serde_json::to_value(summary_only)?,
            )
            .await?;
            run(&app, "summary-only", "PLAIN summary only", mode).await?;
            let summary_request = state.requests.lock().await.last().unwrap().clone();
            assert!(summary_request.to_string().contains(expected));
            assert!(
                !summary_request["tools"]
                    .to_string()
                    .contains("nexus_memory_read")
            );
            assert!(
                !summary_request["tools"]
                    .to_string()
                    .contains("\"memories\"")
            );
            assert_eq!(
                api(
                    &app,
                    "PUT",
                    "threads/reader/local-memory",
                    json!({"use_memories":false})
                )
                .await?
                .0,
                400
            );
            // Host defaults can change; an existing chat retains its namespace.
            let mut changed = settings.clone();
            changed.version = if version == MemoryVersion::V1 {
                MemoryVersion::V2
            } else {
                MemoryVersion::V1
            };
            api(
                &app,
                "PUT",
                "runtime/local-memory",
                serde_json::to_value(&changed)?,
            )
            .await?;
            app.child.kill().await?;
            app = start(app.inner.clone()).await?;
            // Same call IDs in old history must not mask the latest read result.
            std::fs::write(
                home.join(version.directory()).join("MEMORY.md"),
                format!("DETAIL_MARKER RESUME_DETAIL_MARKER {expected}\n"),
            )?;
            let resumed_id = run(&app, "reader", "RETRIEVE resumed", mode).await?;
            assert!(
                app.store
                    .calls(&resumed_id)?
                    .iter()
                    .any(|call| call["call_id"] == "memory-call-2"
                        && call["result"].to_string().contains("RESUME_DETAIL_MARKER"))
            );
            let resumed = state.requests.lock().await.last().unwrap().to_string();
            assert!(resumed.contains(expected) && !resumed.contains(other));
            assert_eq!(
                api(
                    &app,
                    "PUT",
                    "threads/off/local-memory",
                    json!({"use_memories":false})
                )
                .await?
                .0,
                200
            );
            run(&app, "off", "PLAIN disabled chat", mode).await?;
            let off = state.requests.lock().await.last().unwrap().to_string();
            assert!(!off.contains("V1_SUMMARY") && !off.contains("V2_SUMMARY"));
            assert!(!off.contains("nexus_memory_read"));
            changed.enabled = false;
            api(
                &app,
                "PUT",
                "runtime/local-memory",
                serde_json::to_value(changed)?,
            )
            .await?;
            run(&app, "master-off", "PLAIN master disabled", mode).await?;
            let off = state.requests.lock().await.last().unwrap().to_string();
            assert!(!off.contains("V1_SUMMARY") && !off.contains("V2_SUMMARY"));
            run(&app, "off-attempt", "FORCE_READ", mode).await?;
            let denied = state.requests.lock().await.last().unwrap().to_string();
            assert!(!denied.contains("V1_SUMMARY") && !denied.contains("V2_SUMMARY"));
            assert!(!denied.contains("RESUME_DETAIL_MARKER"));
            run(&app, "reader", "PLAIN existing after master off", mode).await?;
            let retained = state.requests.lock().await.last().unwrap().clone();
            assert!(
                retained.to_string().contains(expected),
                "disabling cannot erase prior chat context"
            );
            assert!(!retained["tools"].to_string().contains("nexus_memory_read"));
            assert!(!retained["tools"].to_string().contains("\"memories\""));
            app.child.kill().await?;
            server.abort();
        }
        Ok(())
    }
}
