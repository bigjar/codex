#![cfg(all(feature = "app-server", target_os = "macos"))]
#![allow(clippy::unwrap_used)] // Temporary fixture assertions.
use anyhow::{Result, ensure};
use axum::{Json, Router, extract::State, routing::post};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures::StreamExt;
use serde_json::{Value, json};
use std::{
    future::IntoFuture,
    os::unix::fs::PermissionsExt,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

struct Fixture {
    round: AtomicUsize,
    ptc: bool,
    deny: bool,
    image_seen: AtomicUsize,
}
fn images(v: &Value, found: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            if let Some(s) = o
                .get("image_url")
                .and_then(|v| v.as_str().or_else(|| v["url"].as_str()))
            {
                found.push(s.into());
            }
            for v in o.values() {
                images(v, found);
            }
        }
        Value::Array(a) => {
            for v in a {
                images(v, found)
            }
        }
        _ => {}
    }
}
fn input_steps() -> Vec<(&'static str, Value)> {
    let context =
        |revision: &str| json!({"app_id":"fixture.app","window_id":1,"revision":revision});
    let action = |revision: &str, fields: Value| {
        let mut args = context(revision);
        args.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        args
    };
    vec![
        ("computer_apps", json!({})),
        ("computer_focus", json!({"app_id":"fixture.app"})),
        ("computer_snapshot", json!({"app_id":"fixture.app"})),
        (
            "computer_click",
            action(
                "1",
                json!({"element_index":2,"mouse_button":"right","click_count":2,"key":"Shift","duration_ms":40}),
            ),
        ),
        ("computer_snapshot", json!({"app_id":"fixture.app"})),
        (
            "computer_type",
            action("2", json!({"text":"中文😀\nsecond line\t尾行"})),
        ),
        ("computer_snapshot", json!({"app_id":"fixture.app"})),
        (
            "computer_key",
            action("3", json!({"key":"Cmd+Shift+ArrowLeft","duration_ms":80})),
        ),
        ("computer_snapshot", json!({"app_id":"fixture.app"})),
        (
            "computer_drag",
            action(
                "4",
                json!({"from":[3,4],"to":[20,25],"key":"Option","duration_ms":650}),
            ),
        ),
        ("computer_snapshot", json!({"app_id":"fixture.app"})),
    ]
}
async fn model(State(state): State<Arc<Fixture>>, Json(input): Json<Value>) -> Json<Value> {
    let seed = input["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|m| m["role"] == "user" && m["content"].is_string())
        .is_some_and(|m| m["content"] == "seed");
    if seed {
        return Json(
            json!({"choices":[{"message":{"role":"assistant","content":"Seed ready"},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}),
        );
    }
    let round = state.round.fetch_add(1, Ordering::SeqCst);
    let steps = input_steps();
    let mut found = Vec::new();
    images(&input, &mut found);
    if !found.is_empty() {
        assert!(found.iter().any(|s| s
            == &format!(
                "data:image/jpeg;base64,{}",
                STANDARD.encode(include_bytes!("fixtures/computer.jpg"))
            )));
    }
    if round > 0 && steps[round - 1].0 == "computer_snapshot" {
        assert_eq!(
            found.is_empty(),
            state.deny,
            "each readback must carry typed image evidence"
        );
        if !state.deny {
            state.image_seen.fetch_add(1, Ordering::SeqCst);
        }
    }
    let message = if let Some((tool, args)) = steps.get(round) {
        let args = if state.ptc {
            json!({"code":format!("result = call_tool('{tool}', {args})")})
        } else {
            args.clone()
        };
        json!({"role":"assistant","tool_calls":[{"id":format!("computer-{round}"),"type":"function","function":{"name":if state.ptc{"wb_run_code".into()}else{format!("wb_{tool}")},"arguments":args.to_string()}}]})
    } else {
        assert_eq!(
            state.image_seen.load(Ordering::SeqCst),
            if state.deny { 0 } else { 5 }
        );
        if !state.deny {
            assert!(input.to_string().contains("AX fixture 中文"));
        }
        json!({"role":"assistant","content":"Input operations and window readback verified"})
    };
    Json(
        json!({"choices":[{"message":message,"finish_reason":if round<steps.len(){"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}),
    )
}
async fn scenario(ptc: bool, deny: bool) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let node = std::process::Command::new("which").arg("node").output()?;
    ensure!(node.status.success());
    let node = String::from_utf8(node.stdout)?.trim().to_string();
    let script = temp.path().join("helper.cjs");
    let image = temp.path().join("fixture.jpg");
    std::fs::write(&image, include_bytes!("fixtures/computer.jpg"))?;
    let log = temp.path().join("actions.log");
    std::fs::write(&log, "")?;
    std::fs::write(
        &script,
        format!(
            r#"const fs=require('node:fs'),rl=require('node:readline').createInterface({{input:process.stdin}});let n=0,last='';rl.on('line',line=>{{const r=JSON.parse(line);fs.appendFileSync({log},JSON.stringify(r)+'\n');if(['click','type','key','drag'].includes(r.action)&&(last!=='snapshot'||r.revision!==String(n)))throw Error('Input requires fresh readback');last=r.action;const result=r.action==='status'?{{accessibility:true,screen_capture:true}}:r.action==='apps'?{{apps:[{{app_id:'fixture.app',name:'Fixture'}}]}}:r.action==='snapshot'?{{app_id:r.app_id,window_id:1,revision:String(++n),point_width:32,point_height:32,ax_text:'[1] AX fixture 中文\n[2] Button 测试',elements:[{{element_index:2,role:'AXButton',label:'测试',x:8,y:9,width:12,height:8}}],screenshot:{{data:fs.readFileSync({image}).toString('base64'),mime_type:'image/jpeg',width:32,height:32}}}}:{{sent:true}};console.log(JSON.stringify({{ok:true,result}}));}});"#,
            log = json!(log),
            image = json!(image)
        ),
    )?;
    let helper = temp.path().join("helper.sh");
    std::fs::write(
        &helper,
        format!(
            "#!/bin/sh\nexec '{}' '{}'\n",
            node.replace('\'', "'\\''"),
            script.display()
        ),
    )?;
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755))?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let fixture = Arc::new(Fixture {
        round: AtomicUsize::new(0),
        ptc,
        deny,
        image_seen: AtomicUsize::new(0),
    });
    let server = tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/v1/chat/completions", post(model))
                .with_state(fixture.clone()),
        )
        .into_future(),
    );
    let mut host = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
        .args(["--port", "0", "--workspace"])
        .arg(&root)
        .arg("--data")
        .arg(temp.path().join("data"))
        .env("WORKBENCH_COMPUTER_HELPER", &helper)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let mut lines = BufReader::new(host.stdout.take().unwrap()).lines();
    let line = tokio::time::timeout(Duration::from_secs(15), lines.next_line())
        .await??
        .unwrap();
    let address = line.split('：').nth(1).unwrap();
    let client = reqwest::Client::new();
    client.put(format!("{address}/api/model-settings")).json(&json!({"provider":"fixture","model":"fixture-vision","base_url":format!("{base}/v1"),"protocol":"chat","supports_images":true,"context_tokens":64000,"output_tokens":8192})).send().await?.error_for_status()?;
    let seed = client
        .post(format!("{address}/api/runs/stream"))
        .json(
            &json!({"prompt":"seed","thread_id":"computer-fixture","permission_mode":"read-only"}),
        )
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    ensure!(seed.contains("Seed ready"));
    if !ptc && !deny {
        let endpoint = format!("{address}/api/computer/computer-fixture/permissions");
        let before = std::fs::read_to_string(&log)?;
        assert!(
            !client
                .post(&endpoint)
                .json(&json!({"workspace_id":"default","automatic":"true"}))
                .send()
                .await?
                .status()
                .is_success()
        );
        assert_eq!(
            std::fs::read_to_string(&log)?,
            before,
            "invalid automatic flag must not reach the helper"
        );
        for body in [
            json!({"workspace_id":"default","automatic":true}),
            json!({"workspace_id":"default"}),
        ] {
            client
                .post(&endpoint)
                .json(&body)
                .send()
                .await?
                .error_for_status()?;
        }
        let permission_requests: Vec<Value> = std::fs::read_to_string(&log)?
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|request| request["action"] == "request_permissions")
            .collect();
        assert_eq!(
            permission_requests,
            vec![
                json!({"action":"request_permissions","automatic":true}),
                json!({"action":"request_permissions","automatic":false})
            ]
        );
    }
    if !deny {
        client
        .post(format!("{address}/api/computer/computer-fixture/allow"))
        .json(&json!({"workspace_id":"default","app_id":"fixture.app","enabled":true,"scope":if ptc{"always"}else{"session"}}))
        .send()
        .await?
        .error_for_status()?;
    }
    assert!(
        !client
            .post(format!("{address}/api/computer/computer-fixture/allow"))
            .json(&json!({"workspace_id":"other","app_id":"fixture.app","enabled":true}))
            .send()
            .await?
            .status()
            .is_success()
    );
    let response=client.post(format!("{address}/api/runs/stream")).json(&json!({"prompt":"inspect","thread_id":"computer-fixture","permission_mode":"workspace-write","execution_mode":if ptc{"ptc"}else{"native"}})).send().await?.error_for_status()?;
    let read_events = async {
        let mut stream = response.bytes_stream();
        let mut pending = Vec::new();
        let mut events = Vec::<Value>::new();
        let mut approvals = 0;
        while let Some(chunk) = stream.next().await {
            pending.extend(chunk?);
            while let Some(end) = pending.iter().position(|b| *b == b'\n') {
                let event: Value =
                    serde_json::from_slice(&pending.drain(..=end).collect::<Vec<_>>())?;
                if event["kind"] == "approval_required" {
                    approvals += 1;
                    assert_eq!(event["tool"], "computer_focus");
                    assert!(!std::fs::read_to_string(&log)?.lines().any(|s| {
                        serde_json::from_str::<Value>(s).unwrap()["action"] == "focus"
                    }));
                    client
                        .post(format!(
                            "{address}/api/approvals/{}",
                            event["approval_id"].as_str().unwrap()
                        ))
                        .json(&json!({"approved":!fixture.deny,"scope":"once"}))
                        .send()
                        .await?
                        .error_for_status()?;
                }
                events.push(event);
            }
        }
        assert_eq!(
            approvals, 0,
            "app access must be reused without per-action approval"
        );
        Ok::<_, anyhow::Error>(events)
    };
    let events = tokio::time::timeout(Duration::from_secs(45), read_events).await??;
    assert_eq!(
        events.last().unwrap()["status"],
        if deny { "needs_attention" } else { "completed" },
        "{events:?}"
    );
    let requests = std::fs::read_to_string(&log)?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<serde_json::Result<Vec<_>>>()?;
    let input_requests: Vec<_> = requests
        .iter()
        .filter(|r| {
            matches!(
                r["action"].as_str(),
                Some("focus" | "snapshot" | "click" | "type" | "key" | "drag")
            )
        })
        .collect();
    if deny {
        assert!(
            input_requests.is_empty(),
            "unapproved input must never reach helper: {input_requests:?}"
        );
    } else {
        let expected = input_steps()
            .into_iter()
            .skip(1)
            .map(|(name, mut args)| {
                args["action"] = json!(name.strip_prefix("computer_").unwrap());
                args
            })
            .collect::<Vec<_>>();
        assert_eq!(
            input_requests,
            expected.iter().collect::<Vec<_>>(),
            "native and PTC must preserve every input field and read back between actions"
        );
        assert_eq!(
            fixture.round.load(Ordering::SeqCst),
            input_steps().len() + 1
        );
    }
    assert!(
        !events
            .iter()
            .any(|v| v.to_string().contains("data:image/jpeg;base64,"))
    );
    let panel: Value = client
        .get(format!(
            "{address}/api/computer/computer-fixture?workspace_id=default"
        ))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(panel["result"]["busy"], false);
    if !deny {
        assert_eq!(panel["result"]["snapshot"]["app_id"], "fixture.app");
    }
    if !deny {
        let files = std::fs::read_dir(temp.path().join("data/browser-images"))?
            .collect::<std::io::Result<Vec<_>>>()?;
        assert_eq!(files.len(), 5);
        assert_eq!(
            std::fs::read(files[0].path())?,
            include_bytes!("fixtures/computer.jpg")
        );
    } else {
        assert!(!temp.path().join("data/browser-images").exists());
    }
    let pid = host.id().unwrap();
    tokio::process::Command::new("kill")
        .args(["-INT", &pid.to_string()])
        .status()
        .await?;
    tokio::time::timeout(Duration::from_secs(15), host.wait()).await??;
    server.abort();
    Ok(())
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_input_actions_read_back_and_access_reused() -> Result<()> {
    scenario(false, false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ptc_input_actions_read_back_and_access_reused() -> Result<()> {
    scenario(true, false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unapproved_desktop_action_is_not_sent() -> Result<()> {
    scenario(false, true).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unapproved_ptc_desktop_actions_are_not_sent() -> Result<()> {
    scenario(true, true).await
}
