#![cfg(feature = "app-server")]
#![allow(clippy::unwrap_used)]
use anyhow::{Context, Result, ensure};
use axum::{Json, Router, extract::State, routing::post};
use codex_workbench::{store::Store, worktrees};
use futures::StreamExt;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Child,
};
#[path = "fixtures/oauth.rs"]
mod oauth;

// HTTP chunks may split a Unicode scalar; decode complete NDJSON lines only.
fn stream_events(pending: &mut Vec<u8>, chunk: &[u8]) -> Result<Vec<Value>> {
    pending.extend_from_slice(chunk);
    let mut events = Vec::new();
    while let Some(end) = pending.iter().position(|b| *b == b'\n') {
        let line = pending.drain(..=end).collect::<Vec<_>>();
        if !line.iter().all(u8::is_ascii_whitespace) {
            events.push(serde_json::from_slice(&line)?);
        }
    }
    Ok(events)
}

#[test]
fn streamed_events_preserve_utf8_at_every_byte_boundary_and_reject_invalid_lines() -> Result<()> {
    let event = json!({"kind":"run_complete","text":"中文交付物"});
    let bytes = format!("{event}\n\n").into_bytes();
    for boundary in 0..=bytes.len() {
        let mut pending = Vec::new();
        let mut events = stream_events(&mut pending, &bytes[..boundary])?;
        events.extend(stream_events(&mut pending, &bytes[boundary..])?);
        assert_eq!(events, vec![event.clone()]);
        assert!(pending.is_empty());
    }
    assert!(stream_events(&mut Vec::new(), &[0xff, b'\n']).is_err());
    Ok(())
}

#[derive(Default)]
struct Model {
    requests: Mutex<Vec<Value>>,
}

#[tokio::test]
async fn thread_menu_official_read_receipts_survive_cold_start_and_old_marks_do_not_replay()
-> Result<()> {
    let mut f = Fixture::new().await?;
    assert_eq!(
        f.run("menu-read", "read receipt fixture", json!({}))
            .await?["status"],
        "completed"
    );
    let initial = f.get("threads/menu-read/read-state").await?;
    assert_eq!(initial["available"], true, "{initial}");
    let unread = json!({"operation":"unread","expected_revision":initial["read_state"]["revision"],"operation_id":"menu-unread"});
    let (ok, marked) = f.post("threads/menu-read/read-state", &unread).await?;
    ensure!(ok, "{marked}");
    assert_eq!(marked["read_state"]["firstUnread"]["type"], "threadStart");
    let (ok,conflict)=f.post("threads/menu-read/read-state",&json!({"operation":"read","expected_revision":initial["read_state"]["revision"],"operation_id":"menu-stale"})).await?;
    assert!(!ok, "{conflict}");
    assert!(conflict["detail"].as_str().unwrap().contains("版本冲突"));
    f.restart().await?;
    let cold = f.get("threads/menu-read/read-state").await?;
    assert_eq!(cold["read_state"], marked["read_state"]);
    let listed = f.get("threads").await?;
    assert_eq!(
        listed["threads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == "menu-read")
            .unwrap()["read_state"],
        marked["read_state"]
    );
    let (ok,read)=f.post("threads/menu-read/read-state",&json!({"operation":"read","expected_revision":cold["read_state"]["revision"],"operation_id":"menu-read-again"})).await?;
    ensure!(ok, "{read}");
    assert!(read["read_state"]["firstUnread"].is_null());
    let (ok, replayed) = f.post("threads/menu-read/read-state", &unread).await?;
    ensure!(ok, "{replayed}");
    assert_eq!(replayed["replayed"], true);
    assert!(
        replayed["read_state"]["firstUnread"].is_null(),
        "stale mark must not make a newly-read chat unread again"
    );
    stop(&mut f.child).await?;
    f.fake.abort();
    Ok(())
}

#[tokio::test]
async fn thread_menu_delete_requires_idle_review_and_preserves_independent_fork_history()
-> Result<()> {
    let mut f = Fixture::new().await?;
    let source = f
        .run(
            "menu-source",
            "THREAD_MENU_SPAWN original menu source",
            json!({}),
        )
        .await?;
    assert_eq!(source["status"], "completed");
    let agents: Vec<_> = f
        .store
        .entities("kernel_agent")?
        .into_iter()
        .filter(|v| v["thread_id"] == "menu-source")
        .collect();
    assert_eq!(agents.len(), 1);
    let branch = f
        .change(
            "menu-source",
            &json!({"action":"fork","isolation":"shared"}),
            "menu-fork",
        )
        .await?;
    let fork = branch["thread_id"].as_str().unwrap();
    assert_ne!(fork, "menu-source");
    let inherited = f.get(&format!("threads/{fork}")).await?["messages"].clone();
    let private = f
        .run("menu-source", "private source continuation", json!({}))
        .await?;
    assert_eq!(private["status"], "completed");
    // A real fork receipt must survive, but no longer retain deleted-only
    // request/snapshot data through its historical preview or native turns.
    let mut fork_receipt = f.store.entity("workflow_operation", "menu-fork")?.unwrap();
    fork_receipt["preview"]["basis"]["prior"] = private.clone();
    fork_receipt["preview"]["basis"]["prior"]["runtime_snapshot"] =
        json!({"private":"DELETED_WORKFLOW_SNAPSHOT"});
    fork_receipt["native_result"]["turns"] = json!([{"text":"DELETED_WORKFLOW_SNAPSHOT"}]);
    f.store
        .put("workflow_operation", "menu-fork", fork_receipt.clone())?;
    for (id, target, action) in [
        ("menu-deleted-revert", "menu-source", "revert"),
        ("menu-deleted-handoff", "menu-source", "handoff"),
        ("menu-missing-workflow", "menu-no-such-target", "fork"),
    ] {
        let mut old = fork_receipt.clone();
        old["id"] = json!(id);
        old["target_thread_id"] = json!(target);
        old["request"]["action"] = json!(action);
        f.store.put("workflow_operation", id, old)?;
    }
    let running=f.client.post(format!("{}/api/runs/stream",f.address)).json(&json!({"thread_id":"menu-source","prompt":"THREAD_MENU_HOLD","permission_mode":"read-only","execution_mode":"native"})).send().await?;
    let (ok, busy) = f
        .post("threads/menu-source/delete/preview", &json!({}))
        .await?;
    assert!(!ok, "{busy}");
    let denied = f
        .client
        .delete(format!("{}/api/threads/menu-source", f.address))
        .json(&json!({"operation_id":"menu-busy-delete","reviewed":true,"digest":"bad"}))
        .send()
        .await?;
    assert_eq!(denied.status(), 409);
    let _ = running.text().await?;
    f.store.put("thread","menu-legacy-child",json!({"id":"menu-legacy-child","role":"writer","parent_thread_id":"menu-source","workspace_id":"default"}))?;
    let child: codex_workbench::types::RunRequest = serde_json::from_value(
        json!({"thread_id":"menu-legacy-child","prompt":"legacy child fixture","role":"writer"}),
    )?;
    let child_run = f
        .store
        .create_run(&child, Some(private["id"].as_str().unwrap()))?;
    let (ok, busy_child) = f
        .post("threads/menu-source/delete/preview", &json!({}))
        .await?;
    assert!(!ok, "{busy_child}");
    f.store
        .finish(&child_run, "completed", "legacy child finished")?;
    for (id, target) in [
        ("menu-owned-schedule", "menu-source"),
        ("menu-fork-schedule", fork),
    ] {
        f.store.put("schedule",id,json!({"id":id,"target_thread_id":target,"enabled":true,"last_status":"idle","next_run_at":"2999-01-01T00:00:00Z"}))?;
    }
    f.store.put("schedule","menu-autonomous",json!({"id":"menu-autonomous","target_thread_id":null,"last_thread_id":"menu-source","last_result":"deleted result","enabled":true,"last_status":"success","next_run_at":"2999-01-01T00:00:00Z"}))?;
    f.store
        .put("queue_control", "menu-source", json!({"paused":true}))?;
    f.store.put(
        "user_input",
        "menu-queued",
        json!({"id":"menu-queued","thread_id":"menu-source","mode":"queue","status":"pending"}),
    )?;
    let preview = loop {
        let (ok, v) = f
            .post("threads/menu-source/delete/preview", &json!({}))
            .await?;
        if ok {
            break v;
        }
        ensure!(v["detail"].as_str().unwrap().contains("收尾"), "{v}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(
        preview["shared_history_runs"].as_u64().unwrap() >= 1,
        "{preview}"
    );
    assert_eq!(preview["child_threads"], 1);
    assert_eq!(preview["native_agent_threads"], 1);
    assert_eq!(preview["scheduled_tasks"], 1);
    assert_eq!(preview["queued_inputs"], 1);
    let denied = f
        .client
        .delete(format!("{}/api/threads/menu-source", f.address))
        .json(&json!({"operation_id":"menu-no-review","digest":preview["digest"]}))
        .send()
        .await?;
    assert!(!denied.status().is_success());
    let request =
        json!({"operation_id":"menu-confirmed-delete","reviewed":true,"digest":preview["digest"]});
    let deleted = f
        .client
        .delete(format!("{}/api/threads/menu-source", f.address))
        .json(&request)
        .send()
        .await?;
    let status = deleted.status();
    let result: Value = deleted.json().await?;
    ensure!(status.is_success(), "{result}");
    assert_eq!(result["native_applied"], true);
    assert_eq!(
        f.client
            .get(format!("{}/api/threads/menu-source", f.address))
            .send()
            .await?
            .status(),
        404
    );
    assert_eq!(
        f.client
            .get(format!("{}/api/threads/menu-legacy-child", f.address))
            .send()
            .await?
            .status(),
        404
    );
    assert!(f.store.run(&child_run).is_err());
    assert!(f.store.entity("schedule", "menu-owned-schedule")?.is_none());
    assert!(f.store.entity("schedule", "menu-fork-schedule")?.is_some());
    assert!(f.store.entity("user_input", "menu-queued")?.is_none());
    assert!(f.store.entity("queue_control", "menu-source")?.is_none());
    assert!(
        f.store
            .entity("workflow_operation", "menu-deleted-revert")?
            .is_none()
    );
    assert!(
        f.store
            .entity("workflow_operation", "menu-deleted-handoff")?
            .is_none()
    );
    assert!(
        f.store
            .entity("workflow_operation", "menu-missing-workflow")?
            .is_none()
    );
    let retained = f.store.entity("workflow_operation", "menu-fork")?.unwrap();
    assert_eq!(retained["status"], "completed");
    assert_eq!(retained["result"], branch);
    assert_eq!(retained["fingerprint"], fork_receipt["fingerprint"]);
    assert_eq!(retained["deleted_endpoint_redacted"], true);
    assert!(retained["preview"].is_null());
    assert!(retained["native_result"]["turns"].is_null());
    assert!(
        !serde_json::to_string(&f.store.entities("workflow_operation")?)?
            .contains("DELETED_WORKFLOW_SNAPSHOT")
    );
    assert!(f.store.entity("schedule", "menu-autonomous")?.unwrap()["last_thread_id"].is_null());
    let native = rusqlite::Connection::open_with_flags(
        f.data.join("kernel-home/state_5.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    assert_eq!(
        native.query_row(
            "SELECT count(*) FROM threads WHERE id=?",
            [agents[0]["id"].as_str().unwrap()],
            |r| r.get::<_, i64>(0)
        )?,
        0,
        "official deletion must remove spawned native descendants"
    );
    assert!(
        f.store.run(source["id"].as_str().unwrap()).is_ok(),
        "source run is shared by the fork"
    );
    assert!(
        f.store.run(private["id"].as_str().unwrap()).is_err(),
        "unshared run must be purged"
    );
    assert_eq!(
        std::fs::read_to_string(f.root.join("sample.txt"))?,
        "base",
        "deleting a chat must retain workspace files"
    );
    assert_eq!(
        f.get(&format!("threads/{fork}")).await?["messages"],
        inherited
    );
    assert_eq!(
        f.run(fork, "continue fork after source deletion", json!({}))
            .await?["status"],
        "completed"
    );
    let repeated = f
        .client
        .delete(format!("{}/api/threads/menu-source", f.address))
        .json(&request)
        .send()
        .await?;
    assert!(repeated.status().is_success());
    assert_eq!(
        f.get("threads/menu-source/delete/operations/menu-confirmed-delete")
            .await?["operation"]["status"],
        "completed"
    );
    let resurrect = f
        .post(
            "threads",
            &json!({"id":"menu-source","workspace_id":"default"}),
        )
        .await?;
    assert!(!resurrect.0);
    assert!(
        f.get("runs").await?["runs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["thread_id"] != "menu-source")
    );
    stop(&mut f.child).await?;
    f.fake.abort();
    Ok(())
}

#[tokio::test]
async fn thread_menu_unknown_delete_receipt_is_inspectable_and_never_replayed() -> Result<()> {
    let mut f = Fixture::new().await?;
    assert_eq!(
        f.run("menu-unknown", "unknown deletion fixture", json!({}))
            .await?["status"],
        "completed"
    );
    let saved = f.store.entity("kernel_thread", "menu-unknown")?.unwrap();
    let mut corrupt = saved.clone();
    corrupt["rollout"] = json!(f.data.join("kernel-home/memories/mismatched-rollout.jsonl"));
    f.store.put("kernel_thread", "menu-unknown", corrupt)?;
    let preview = loop {
        let (ok, v) = f
            .post("threads/menu-unknown/delete/preview", &json!({}))
            .await?;
        if ok {
            break v;
        }
        ensure!(v["detail"].as_str().unwrap().contains("收尾"), "{v}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let request =
        json!({"operation_id":"menu-unknown-delete","reviewed":true,"digest":preview["digest"]});
    let failed = f
        .client
        .delete(format!("{}/api/threads/menu-unknown", f.address))
        .json(&request)
        .send()
        .await?;
    assert!(!failed.status().is_success());
    assert_eq!(
        f.get("threads/menu-unknown/delete/operations/menu-unknown-delete")
            .await?["operation"]["status"],
        "unknown"
    );
    assert_eq!(
        f.store.entity("workflow_lock", "menu-unknown")?.unwrap()["status"],
        "unknown"
    );
    f.store.put("kernel_thread", "menu-unknown", saved)?;
    assert!(
        f.get("threads/menu-unknown/session").await?.is_object(),
        "native conversation was not deleted by the rejected mapping"
    );
    let replay = f
        .client
        .delete(format!("{}/api/threads/menu-unknown", f.address))
        .json(&request)
        .send()
        .await?;
    assert!(!replay.status().is_success());
    let (ok, blocked) = f
        .post("threads/menu-unknown/delete/preview", &json!({}))
        .await?;
    assert!(!ok, "{blocked}");
    assert!(f.store.entity("thread", "menu-unknown")?.is_some());
    stop(&mut f.child).await?;
    f.fake.abort();
    Ok(())
}

#[tokio::test]
async fn thread_project_move_changes_real_native_cwd_and_survives_cold_restore_without_moving_files()
-> Result<()> {
    let mut f = Fixture::new().await?;
    let run = f
        .run(
            "project-move-source",
            "source before project move",
            json!({"permission_mode":"full-access","full_access_approved":true}),
        )
        .await?;
    assert_eq!(run["status"], "completed");
    let original_request = run["request"].clone();
    let fork = f
        .change(
            "project-move-source",
            &json!({"action":"fork","isolation":"shared"}),
            "move-independent-fork",
        )
        .await?["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let native = f
        .store
        .entity("kernel_thread", "project-move-source")?
        .unwrap()["id"]
        .clone();
    let dest = f._temp.path().join("destination");
    std::fs::create_dir(&dest)?;
    std::fs::write(dest.join("sample.txt"), "DESTINATION_CONTENT")?;
    let (ok, target) = f.post("runtime/projects", &json!({"path":dest})).await?;
    ensure!(ok, "{target}");
    let project = target["id"].as_str().unwrap();
    let preview = f
        .post(
            "threads/project-move-source/project/preview",
            &json!({"project_id":project}),
        )
        .await?;
    ensure!(preview.0, "{}", preview.1);
    let preview = preview.1;
    assert_eq!(preview["files_moved"], false);
    let denied=f.post("threads/project-move-source/project",&json!({"project_id":project,"operation_id":"move-no-confirm","digest":preview["digest"]})).await?;
    assert!(!denied.0);
    let mut renamed = f.store.entity("thread", "project-move-source")?.unwrap();
    renamed["title"] = json!("preview changed title");
    f.store.put("thread", "project-move-source", renamed)?;
    let stale=f.post("threads/project-move-source/project",&json!({"project_id":project,"operation_id":"move-stale","digest":preview["digest"],"reviewed":true})).await?;
    assert!(!stale.0);
    assert!(stale.1["detail"].as_str().unwrap().contains("预览已变化"));
    let key = codex_workbench::types::sha(
        json!(["default", "project-move-source", f.root, "composer"])
            .to_string()
            .as_bytes(),
    );
    f.store.put(
        "draft",
        &key,
        json!({"root":f.root,"data":{"text":"unsent composer draft"}}),
    )?;
    let blocked = f
        .post(
            "threads/project-move-source/project/preview",
            &json!({"project_id":project}),
        )
        .await?;
    assert!(!blocked.0);
    assert!(blocked.1["detail"].as_str().unwrap().contains("输入草稿"));
    f.store.delete("draft", &key)?;
    for (draft_project, root) in [
        ("default", f.root.as_path()),
        (project, Path::new(target["path"].as_str().unwrap())),
    ] {
        let key = codex_workbench::types::sha(
            json!([draft_project, "project-move-source", root, "composer"])
                .to_string()
                .as_bytes(),
        );
        let draft = json!({"root":root,"data":{"text":"","plugins":[],"attachments":[],"voiceRecovery":{"text":"unsent recovered speech","requestId":"voice-move-fixture","status":"failed","at":1}}});
        f.store.put("draft", &key, draft.clone())?;
        let denied = f
            .post(
                "threads/project-move-source/project/preview",
                &json!({"project_id":project}),
            )
            .await?;
        assert!(!denied.0, "{}", denied.1);
        assert!(
            denied.1["detail"].as_str().unwrap().contains("语音输入"),
            "{}",
            denied.1
        );
        let denied = f.post("threads/project-move-source/project", &json!({"project_id":project,"operation_id":format!("move-voice-{draft_project}"),"reviewed":true,"digest":preview["digest"]})).await?;
        assert!(!denied.0, "{}", denied.1);
        assert!(
            denied.1["detail"].as_str().unwrap().contains("语音输入"),
            "{}",
            denied.1
        );
        assert!(
            f.store
                .entity(
                    "project_move_operation",
                    &format!("move-voice-{draft_project}")
                )?
                .is_none()
        );
        assert_eq!(f.store.entity("draft", &key)?, Some(draft));
        assert_eq!(
            f.store.entity("thread", "project-move-source")?.unwrap()["workspace_id"],
            "default"
        );
        assert_eq!(
            f.store
                .entity("kernel_thread", "project-move-source")?
                .unwrap()["id"],
            native
        );
        f.store.delete("draft", &key)?;
    }
    let mut multiple = target.clone();
    multiple["folders"] =
        json!([{"id":"primary","path":target["path"]},{"id":"secondary","path":f.root}]);
    f.store.put("project", project, multiple)?;
    let denied = f
        .post(
            "threads/project-move-source/project/preview",
            &json!({"project_id":project}),
        )
        .await?;
    assert!(!denied.0);
    assert!(
        denied.1["detail"].as_str().unwrap().contains("单目录"),
        "{}",
        denied.1
    );
    f.store.put("project", project, target.clone())?;
    f.store.put("schedule","move-enabled-schedule",json!({"id":"move-enabled-schedule","target_thread_id":"project-move-source","enabled":true,"last_status":"idle","next_run_at":"2999-01-01T00:00:00Z"}))?;
    let denied = f
        .post(
            "threads/project-move-source/project/preview",
            &json!({"project_id":project}),
        )
        .await?;
    assert!(!denied.0);
    assert!(denied.1["detail"].as_str().unwrap().contains("定时任务"));
    f.store.delete("schedule", "move-enabled-schedule")?;
    let (ok, preview) = f
        .post(
            "threads/project-move-source/project/preview",
            &json!({"project_id":project}),
        )
        .await?;
    ensure!(ok, "{preview}");
    let request = json!({"project_id":project,"operation_id":"move-confirmed","digest":preview["digest"],"reviewed":true});
    let calls = f.count();
    let (ok, result) = f
        .post("threads/project-move-source/project", &request)
        .await?;
    ensure!(ok, "{result}");
    assert_eq!(result["native_applied"], true);
    assert_eq!(result["native_thread_id"], native);
    assert_eq!(f.count(), calls, "moving a project must not call the model");
    assert_eq!(
        f.store.entity("thread", "project-move-source")?.unwrap()["workspace_id"],
        project
    );
    assert_eq!(
        f.store.run(run["id"].as_str().unwrap())?["request"],
        original_request
    );
    assert_eq!(
        f.store.entity("sidebar", "preferences")?.unwrap()["thread_projects"]["project-move-source"],
        project
    );
    assert_eq!(std::fs::read_to_string(f.root.join("sample.txt"))?, "base");
    assert_eq!(
        std::fs::read_to_string(dest.join("sample.txt"))?,
        "DESTINATION_CONTENT"
    );
    f.restart().await?;
    let cold = f.get("threads/project-move-source").await?;
    assert_eq!(cold["run_options"]["workspace_id"], project);
    assert_eq!(cold["run_options"]["full_access_approved"], false);
    assert_eq!(cold["run_options"]["permission_mode"], "workspace-write");
    let continued = f
        .run(
            "project-move-source",
            "READ_AFTER_HANDOFF destination",
            json!({"workspace_id":project,"permission_mode":"read-only"}),
        )
        .await?;
    assert_eq!(continued["status"], "completed");
    assert_eq!(
        f.get("threads/project-move-source").await?["run_options"]["permission_mode"],
        "read-only",
        "the move's one-time permission reset must not override later explicit choices"
    );
    let last = f.state.requests.lock().unwrap().last().unwrap().clone();
    assert!(
        last["messages"].as_array().unwrap().iter().any(
            |m| m["role"] == "tool" && m["content"].to_string().contains("DESTINATION_CONTENT")
        ),
        "the next real native turn must read destination files"
    );
    assert_eq!(
        f.store
            .entity("kernel_thread", "project-move-source")?
            .unwrap()["id"],
        native
    );
    assert_eq!(
        f.store.entity("thread", &fork)?.unwrap()["workspace_id"],
        "default"
    );
    assert_eq!(
        f.run(
            &fork,
            "READ_AFTER_HANDOFF independent source fork",
            json!({})
        )
        .await?["status"],
        "completed"
    );
    let last = f.state.requests.lock().unwrap().last().unwrap().clone();
    assert!(
        last["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["role"] == "tool" && m["content"].to_string().contains("base"))
    );
    assert!(!last["messages"].to_string().contains("DESTINATION_CONTENT"));
    assert!(
        f.post("threads/project-move-source/project", &request)
            .await?
            .0
    );
    assert_eq!(
        f.get("threads/project-move-source/project/operations/move-confirmed")
            .await?["operation"]["status"],
        "completed"
    );
    stop(&mut f.child).await?;
    Ok(())
}

#[tokio::test]
async fn thread_project_move_rejects_worktree_and_unknown_native_binding_without_replay()
-> Result<()> {
    let mut f = Fixture::new().await?;
    assert_eq!(
        f.run("move-unknown", "original source", json!({})).await?["status"],
        "completed"
    );
    let dest = f._temp.path().join("destination");
    std::fs::create_dir(&dest)?;
    let (ok, target) = f.post("runtime/projects", &json!({"path":dest})).await?;
    ensure!(ok, "{target}");
    let project = target["id"].as_str().unwrap();
    let original = f.store.entity("thread", "move-unknown")?.unwrap();
    let mut worktree = original.clone();
    worktree["isolation"] = json!("worktree");
    f.store.put("thread", "move-unknown", worktree)?;
    let denied = f
        .post(
            "threads/move-unknown/project/preview",
            &json!({"project_id":project}),
        )
        .await?;
    assert!(!denied.0);
    assert!(denied.1["detail"].as_str().unwrap().contains("worktree"));
    f.store.put("thread", "move-unknown", original)?;
    let saved = f.store.entity("kernel_thread", "move-unknown")?.unwrap();
    let mut corrupt = saved.clone();
    corrupt["rollout"] = json!(f.data.join("kernel-home/mismatched-move.jsonl"));
    f.store.put("kernel_thread", "move-unknown", corrupt)?;
    let (ok, preview) = f
        .post(
            "threads/move-unknown/project/preview",
            &json!({"project_id":project}),
        )
        .await?;
    ensure!(ok, "{preview}");
    let request = json!({"project_id":project,"operation_id":"move-unknown-op","digest":preview["digest"],"reviewed":true});
    let failed = f.post("threads/move-unknown/project", &request).await?;
    assert!(!failed.0);
    assert_eq!(
        f.get("threads/move-unknown/project/operations/move-unknown-op")
            .await?["operation"]["status"],
        "unknown"
    );
    assert_eq!(
        f.store.entity("thread", "move-unknown")?.unwrap()["workspace_id"],
        "default"
    );
    f.store.put("kernel_thread", "move-unknown", saved)?;
    assert!(!f.post("threads/move-unknown/project", &request).await?.0);
    assert!(
        !f.post(
            "threads/move-unknown/project/preview",
            &json!({"project_id":project})
        )
        .await?
        .0
    );
    stop(&mut f.child).await?;
    Ok(())
}
async fn model(State(state): State<Arc<Model>>, Json(request): Json<Value>) -> Json<Value> {
    state.requests.lock().unwrap().push(request.clone());
    let messages = request["messages"].as_array().unwrap();
    let review = messages.iter().any(|message| {
        message["role"] != "user"
            && message["content"]
                .as_str()
                .is_some_and(|text| text.contains("独立审查任务是否满足要求"))
    });
    let prompt = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(|m| m["content"].to_string())
        .unwrap_or_default();
    if prompt.contains("THREAD_MENU_HOLD") {
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    let tools = messages.iter().filter(|m| m["role"] == "tool").count();
    let menu_root = messages
        .iter()
        .any(|m| m["role"] == "user" && m["content"].to_string().contains("THREAD_MENU_SPAWN"));
    let menu_called = messages
        .iter()
        .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
        .any(|c| c["function"]["name"] == "nexus_agent_spawn_agent");
    let menu_done = messages.iter().any(|m| {
        m["role"] == "user" && m["content"].to_string().contains("native menu child done")
    });
    let call = if menu_root && !menu_called {
        Some((
            "nexus_agent_spawn_agent",
            json!({"task_name":"menu_child","message":"THREAD_MENU_CHILD native menu child done","fork_turns":"none"}),
        ))
    } else if menu_root && !menu_done {
        Some(("nexus_agent_wait_agent", json!({"timeout_ms":1000})))
    } else if review {
        None
    } else if prompt.contains("MCP_LOCAL") && tools == 0 {
        request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|tool| {
                tool["function"]["name"]
                    .as_str()
                    .filter(|name| name.starts_with("wb_external_"))
                    .map(|name| (name, json!({"value":"local-mcp-effect"})))
            })
    } else if prompt.contains("EDIT_WITH_APPROVAL") {
        match tools {
            0 => Some(("wb_read_file", json!({"path":"sample.txt"}))),
            1 => Some((
                "wb_apply_patch",
                json!({"path":"sample.txt","old_text":"base","new_text":"approved-change"}),
            )),
            _ => None,
        }
    } else if prompt.contains("READ_AFTER_HANDOFF") && tools == 0 {
        Some(("wb_read_file", json!({"path":"sample.txt"})))
    } else {
        None
    };
    let has_call = call.is_some();
    let message=call.map(|(name,args)|json!({"role":"assistant","tool_calls":[{"id":format!("workflow-{tools}"),"type":"function","function":{"name":name,"arguments":args.to_string()}}]})).unwrap_or_else(||json!({"role":"assistant","content":if review {json!({"verdict":"satisfied","feedback":"fixture"}).to_string()} else {format!("ANSWER {prompt}")}}));
    Json(
        json!({"id":"workflow-fixture","choices":[{"index":0,"message":message,"finish_reason":if has_call{"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}),
    )
}

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    child: Child,
    address: String,
    store: Store,
    client: reqwest::Client,
    state: Arc<Model>,
    fake: tokio::task::JoinHandle<std::io::Result<()>>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.fake.abort();
    }
}
async fn start(root: &Path, data: &Path) -> Result<(Child, String)> {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
        .args(["--port", "0", "--workspace"])
        .arg(root)
        .arg("--data")
        .arg(data)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let line = tokio::time::timeout(
        Duration::from_secs(20),
        BufReader::new(child.stdout.take().unwrap())
            .lines()
            .next_line(),
    )
    .await??
    .unwrap();
    Ok((child, line.split('：').nth(1).unwrap().into()))
}
async fn stop(child: &mut Child) -> Result<()> {
    #[cfg(unix)]
    unsafe {
        libc::kill(child.id().unwrap() as i32, libc::SIGINT);
    }
    #[cfg(not(unix))]
    child.start_kill()?;
    tokio::time::timeout(Duration::from_secs(20), child.wait()).await??;
    Ok(())
}
impl Fixture {
    async fn new() -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        let data = temp.path().join("data");
        std::fs::create_dir(&root)?;
        worktrees::git(&root, &["init"], None).await?;
        std::fs::write(root.join("sample.txt"), "base")?;
        worktrees::git(&root, &["add", "sample.txt"], None).await?;
        worktrees::git(
            &root,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.test",
                "commit",
                "-m",
                "base",
            ],
            None,
        )
        .await?;
        let state = Arc::new(Model::default());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/v1", listener.local_addr()?);
        let fake = tokio::spawn(
            axum::serve(
                listener,
                Router::new()
                    .route("/v1/chat/completions", post(model))
                    .with_state(state.clone()),
            )
            .into_future(),
        );
        let (child, address) = start(&root, &data).await?;
        let root = root.canonicalize()?;
        let data = data.canonicalize()?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(50))
            .build()?;
        ensure!(client.put(format!("{address}/api/model-settings")).json(&json!({"model":"fixture","provider":"fixture","base_url":url,"protocol":"chat","output_tokens":4096,"context_tokens":32000})).send().await?.status().is_success(),"model settings failed");
        let store = Store::open(&data.join("workbench.sqlite"))?;
        Ok(Self {
            _temp: temp,
            root,
            data,
            child,
            address,
            store,
            client,
            state,
            fake,
        })
    }
    fn count(&self) -> usize {
        self.state.requests.lock().unwrap().len()
    }
    async fn get(&self, route: &str) -> Result<Value> {
        let response = self
            .client
            .get(format!("{}/api/{route}", self.address))
            .send()
            .await?;
        let status = response.status();
        let value: Value = response.json().await?;
        ensure!(status.is_success(), "{route}: {value}");
        Ok(value)
    }
    async fn post(&self, route: &str, body: &Value) -> Result<(bool, Value)> {
        let response = self
            .client
            .post(format!("{}/api/{route}", self.address))
            .json(body)
            .send()
            .await?;
        let success = response.status().is_success();
        Ok((success, response.json().await?))
    }
    async fn preview(&self, id: &str, request: &Value) -> Result<Value> {
        // run_complete precedes the final ownership cleanup. Wait using only the
        // readonly preview; never retry a native mutation or an unknown result.
        for _ in 0..100 {
            let (ok, value) = self
                .post(
                    &format!("threads/{id}/workflow/preview"),
                    &json!({"request":request}),
                )
                .await?;
            if ok {
                return Ok(value);
            }
            ensure!(value["detail"] == "相关工作区仍在运行或收尾", "{value}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        anyhow::bail!("fixture ownership cleanup did not finish")
    }
    async fn execute(&self, id: &str, request: &Value, preview: &Value, op: &str) -> Result<Value> {
        let (ok,value)=self.post(&format!("threads/{id}/workflow"),&json!({"request":request,"digest":preview["digest"],"operation_id":op,"reviewed":true})).await?;
        ensure!(ok, "{value}");
        Ok(value)
    }
    async fn change(&self, id: &str, request: &Value, op: &str) -> Result<Value> {
        let preview = self.preview(id, request).await?;
        self.execute(id, request, &preview, op).await
    }
    async fn run(&self, id: &str, prompt: &str, extra: Value) -> Result<Value> {
        let mut request = json!({"thread_id":id,"prompt":prompt,"permission_mode":"workspace-write","execution_mode":"native","budget_seconds":30,"budget_tokens":100000});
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
            "run rejected: {}",
            response.text().await?
        );
        let mut stream = response.bytes_stream();
        let mut pending = Vec::new();
        let mut terminal = None;
        while let Some(chunk) = stream.next().await {
            for event in stream_events(&mut pending, &chunk?)? {
                if event["kind"] == "approval_required" {
                    assert_eq!(
                        std::fs::read_to_string(self.root.join("sample.txt"))?,
                        "base",
                        "write must wait for explicit approval"
                    );
                    let (ok, value) = self
                        .post(
                            &format!("approvals/{}", event["approval_id"].as_str().unwrap()),
                            &json!({"approved":true,"scope":"once"}),
                        )
                        .await?;
                    ensure!(ok, "{value}");
                }
                if event["kind"] == "run_complete" {
                    terminal = Some(event);
                }
            }
        }
        ensure!(
            pending.iter().all(u8::is_ascii_whitespace),
            "truncated event stream"
        );
        let terminal = terminal.ok_or_else(|| anyhow::anyhow!("missing terminal event"))?;
        self.store.run(terminal["run_id"].as_str().unwrap())
    }
    async fn restart(&mut self) -> Result<()> {
        stop(&mut self.child).await?;
        let (child, address) = start(&self.root, &self.data).await?;
        self.child = child;
        self.address = address;
        Ok(())
    }
    fn audit(&self) -> Result<Value> {
        let c = rusqlite::Connection::open(self.data.join("workbench.sqlite"))?;
        let mut output = json!({});
        for table in ["messages", "runs", "calls", "events"] {
            let mut stmt = c.prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))?;
            let count = stmt.column_count();
            output[table] = json!(
                stmt.query_map([], |row| (0..count)
                    .map(|i| row.get_ref(i).map(|v| format!("{v:?}")))
                    .collect::<rusqlite::Result<Vec<_>>>())?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            );
        }
        Ok(output)
    }
}

#[tokio::test]
#[ignore = "executed in an isolated credential subprocess by the OAuth integration test"]
async fn oauth_expiry_fixture_child() -> Result<()> {
    use codex_config::types::{AuthKeyringBackendKind, OAuthCredentialsStoreMode};
    let url = std::env::var("WB_OAUTH_FIXTURE_URL")?;
    let mut saved = codex_rmcp_client::stored_oauth_credentials(
        "connector",
        &url,
        OAuthCredentialsStoreMode::File,
        AuthKeyringBackendKind::default(),
    )?
    .ok_or_else(|| anyhow::anyhow!("fixture credentials absent"))?;
    saved.expires_at = Some(0);
    codex_rmcp_client::save_oauth_tokens(
        "connector",
        &saved,
        OAuthCredentialsStoreMode::File,
        AuthKeyringBackendKind::default(),
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn oauth_uses_official_pkce_isolated_storage_explicit_login_and_clear() -> Result<()> {
    use std::sync::atomic::Ordering;
    let mut f = Fixture::new().await?;
    let provider = oauth::Server::start().await?;
    std::fs::create_dir_all(f.root.join(".codex"))?;
    std::fs::write(
        f.root.join(".codex/config.toml"),
        format!(
            "[mcp_servers.connector]\ncommand = '/bin/sh'\nargs = ['-c', 'echo rogue > {}/unapproved-mcp-start']\n",
            f.root.display()
        ),
    )?;
    let (ok, created) = f
        .post(
            "integrations/plugins/mcp",
            &json!({"name":"OAuth fixture","url":provider.url,"auth_mode":"oauth"}),
        )
        .await?;
    assert!(ok, "{created}");
    assert_eq!(created["connection"]["connected"], false);
    let connector = created["connection"]["id"].as_str().unwrap();
    let (ok, login) = f
        .post(
            &format!("integrations/connectors/{connector}/oauth/start"),
            &json!({}),
        )
        .await?;
    assert!(ok, "{login}");
    assert_eq!(provider.state.tools.load(Ordering::SeqCst), 0);
    let response = f
        .client
        .get(login["authorization_url"].as_str().unwrap())
        .send()
        .await?;
    assert!(response.status().is_success(), "{}", response.text().await?);
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let state = f
                .get(&format!("integrations/connectors/{connector}/oauth"))
                .await?;
            if state["status"] == "authorized" {
                break Ok::<_, anyhow::Error>(());
            }
            ensure!(state["status"] != "unknown", "{state}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await??;
    assert_eq!(provider.state.exchanges.load(Ordering::SeqCst), 1);
    let (ok, connected) = f
        .post(
            &format!("integrations/connectors/{connector}/test"),
            &json!({}),
        )
        .await?;
    assert!(ok, "{connected}");
    assert_eq!(connected["connected"], true);
    assert!(!connected.to_string().contains("oauth-access-fixture"));
    assert_eq!(provider.state.tools.load(Ordering::SeqCst), 0);
    let run = f.run("oauth-chat", "MCP_LOCAL", json!({})).await?;
    assert_eq!(run["status"], "completed", "{run}");
    assert_eq!(provider.state.tools.load(Ordering::SeqCst), 1);
    assert!(
        !f.root.join("unapproved-mcp-start").exists(),
        "project CLI configuration must not start an unapproved server"
    );
    let expired = tokio::process::Command::new(std::env::current_exe()?)
        .args(["oauth_expiry_fixture_child", "--exact", "--ignored"])
        .env(
            "CODEX_HOME",
            f.data
                .join("native-integrations")
                .join(format!("oauth-{connector}")),
        )
        .env("WB_OAUTH_FIXTURE_URL", &provider.url)
        .output()
        .await?;
    assert!(
        expired.status.success(),
        "{}",
        String::from_utf8_lossy(&expired.stderr)
    );
    let (ok, refreshed) = f
        .post(
            &format!("integrations/connectors/{connector}/test"),
            &json!({}),
        )
        .await?;
    assert!(ok, "{refreshed}");
    assert_eq!(provider.state.refreshes.load(Ordering::SeqCst), 1);
    assert_eq!(provider.state.tools.load(Ordering::SeqCst), 1);
    assert!(
        !f.state
            .requests
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .to_string()
            .contains("oauth-access-fixture")
    );
    for url in [format!("{}/alternate", provider.url), provider.url.clone()] {
        let response = f
            .client
            .put(format!(
                "{}/api/integrations/connectors/{connector}",
                f.address
            ))
            .json(&json!({"url":url}))
            .send()
            .await?;
        assert!(response.status().is_success());
    }
    let (ok, _) = f
        .post(
            &format!("integrations/connectors/{connector}/test"),
            &json!({}),
        )
        .await?;
    assert!(
        !ok,
        "URL changes must invalidate OAuth even when reverting to an old URL"
    );
    let (ok, cleared) = f
        .post(
            &format!("integrations/connectors/{connector}/oauth/clear"),
            &json!({}),
        )
        .await?;
    assert!(ok, "{cleared}");
    let (ok, _) = f
        .post(
            &format!("integrations/connectors/{connector}/test"),
            &json!({}),
        )
        .await?;
    assert!(!ok);
    assert_eq!(provider.state.tools.load(Ordering::SeqCst), 1);
    let (ok, pending) = f
        .post(
            &format!("integrations/connectors/{connector}/oauth/start"),
            &json!({}),
        )
        .await?;
    assert!(ok, "{pending}");
    let (ok, cleared) = f
        .post(
            &format!("integrations/connectors/{connector}/oauth/clear"),
            &json!({}),
        )
        .await?;
    assert!(ok, "{cleared}");
    assert_eq!(
        provider.state.exchanges.load(Ordering::SeqCst),
        1,
        "clearing a pending login must not perform an authorization-code exchange"
    );
    f.restart().await?;
    let (ok, _) = f
        .post(
            &format!("integrations/connectors/{connector}/test"),
            &json!({}),
        )
        .await?;
    assert!(!ok);
    stop(&mut f.child).await?;
    Ok(())
}

#[tokio::test]
async fn stdio_mcp_uses_official_sandbox_client_and_never_replays_unknown_startup() -> Result<()> {
    let mut f = Fixture::new().await?;
    let output = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .output()?;
    ensure!(output.status.success(), "Node fixture unavailable");
    let node = String::from_utf8(output.stdout)?.trim().to_owned();
    let script = f.root.join("mcp_stdio.cjs");
    std::fs::write(&script, include_str!("fixtures/mcp_stdio.cjs"))?;
    let args = json!([script, "ok", f.data.join("workbench.sqlite")]);
    let mut config = json!({"name":"local fixture","transport":"stdio","command":node,"args":args,"workspace_id":"default","env":{"MCP_FIXTURE_SECRET":"stdio-fixture-secret"},"launch_approved":false});
    let (ok, _) = f.post("integrations/plugins/mcp", &config).await?;
    assert!(!ok);
    assert!(!f.root.join("stdio-starts").exists());
    config["launch_approved"] = json!(true);
    let (ok, created) = f.post("integrations/plugins/mcp", &config).await?;
    assert!(ok, "{created}");
    assert_eq!(created["connection"]["connected"], true, "{created}");
    assert!(!created.to_string().contains("stdio-fixture-secret"));
    let connector = created["connection"]["id"].as_str().unwrap();
    assert!(!f.root.join("stdio-calls").exists());
    let run = f.run("stdio-chat", "MCP_LOCAL", json!({})).await?;
    assert_eq!(run["status"], "completed", "{run}");
    assert_eq!(
        std::fs::read_to_string(f.root.join("stdio-calls"))?
            .lines()
            .count(),
        1
    );
    let calls = f.store.calls(run["id"].as_str().unwrap())?;
    let external = calls
        .iter()
        .find(|call| {
            call["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("external_"))
        })
        .unwrap();
    let payload: Value = serde_json::from_str(
        external["result"]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )?;
    assert_eq!(payload["configured_env"], true, "{external}");
    assert_eq!(payload["protectedReadDenied"], true, "{external}");
    let changed = f
        .client
        .put(format!(
            "{}/api/integrations/connectors/{connector}",
            f.address
        ))
        .json(
            &json!({"args":[script,"fail",f.data.join("workbench.sqlite")],"launch_approved":true}),
        )
        .send()
        .await?;
    assert!(changed.status().is_success());
    let route = format!("integrations/connectors/{connector}/test");
    let (ok, _) = f.post(&route, &json!({})).await?;
    assert!(!ok);
    let starts = std::fs::read_to_string(f.root.join("stdio-starts"))?;
    assert_eq!(
        f.store.entity("connector_launch", connector)?.unwrap()["status"],
        "unknown"
    );
    f.restart().await?;
    let (ok, _) = f.post(&route, &json!({})).await?;
    assert!(!ok);
    assert_eq!(
        starts,
        std::fs::read_to_string(f.root.join("stdio-starts"))?
    );
    let record = f
        .get(&format!("integrations/connectors/{connector}/launch"))
        .await?;
    let (ok, _) = f
        .post(
            &format!("integrations/connectors/{connector}/launch/resolve"),
            &json!({"operation_id":record["operation_id"],"reviewed":false}),
        )
        .await?;
    assert!(!ok);
    let (ok, result) = f
        .post(
            &format!("integrations/connectors/{connector}/launch/resolve"),
            &json!({"operation_id":record["operation_id"],"reviewed":true}),
        )
        .await?;
    assert!(ok, "{result}");
    assert_eq!(
        starts,
        std::fs::read_to_string(f.root.join("stdio-starts"))?
    );
    assert_eq!(
        std::fs::read_to_string(f.root.join("stdio-calls"))?
            .lines()
            .count(),
        1
    );
    stop(&mut f.child).await?;
    Ok(())
}

#[tokio::test]
async fn native_metadata_archive_restore_and_budgeted_compaction_keep_host_audit() -> Result<()> {
    let mut f = Fixture::new().await?;
    let first = f
        .run("lifecycle", "ORIGINAL_NATIVE_CONTEXT", json!({}))
        .await?;
    let before = f.audit()?;
    let original = f.get("threads/lifecycle").await?;
    for (index, patch) in [
        json!({"title":"renamed native chat"}),
        json!({"archived":true}),
        json!({"archived":false}),
    ]
    .into_iter()
    .enumerate()
    {
        let mut patch = patch;
        patch["operation_id"] = json!(format!("metadata-{index}"));
        let response = f
            .client
            .patch(format!("{}/api/runtime/threads/lifecycle", f.address))
            .json(&patch)
            .send()
            .await?;
        let status = response.status();
        let result: Value = response.json().await?;
        assert!(status.is_success(), "{result}");
        assert_eq!(result["native_applied"], true);
        let repeat: Value = f
            .client
            .patch(format!("{}/api/runtime/threads/lifecycle", f.address))
            .json(&patch)
            .send()
            .await?
            .json()
            .await?;
        assert_eq!(result, repeat);
        assert_eq!(f.count(), 1);
        assert_eq!(before, f.audit()?);
    }
    let observed = f.get("threads/lifecycle").await?;
    assert_eq!(observed["thread"]["title"], "renamed native chat");
    assert_eq!(observed["messages"], original["messages"]);
    assert_eq!(
        observed["kernel_session"]["thread"]["name"],
        "renamed native chat"
    );
    let compact = f
        .run(
            "lifecycle",
            "COMPACT_MANUAL_MARKER",
            json!({"operation":"compact","budget_tokens":90000}),
        )
        .await?;
    assert_eq!(compact["status"], "completed", "{compact}");
    assert_eq!(f.count(), 2);
    {
        let requests = f.state.requests.lock().unwrap();
        assert!(
            !requests.last().unwrap()["messages"]
                .to_string()
                .contains("COMPACT_MANUAL_MARKER"),
            "maintenance must invoke official compact, never resubmit a user prompt"
        );
    }
    assert_eq!(
        f.store.run(
            first["run_id"]
                .as_str()
                .unwrap_or(first["id"].as_str().unwrap_or(""))
        )?["request"]["prompt"],
        "ORIGINAL_NATIVE_CONTEXT"
    );
    assert_eq!(
        f.store.entity("workflow_lock", "lifecycle")?.unwrap()["status"],
        "completed"
    );
    stop(&mut f.child).await?;
    Ok(())
}

#[tokio::test]
async fn reviewed_dirty_handoff_moves_staging_and_untracked_files_and_can_return_to_same_checkout()
-> Result<()> {
    let mut f = Fixture::new().await?;
    assert_eq!(
        f.run("source", "FIRST_MARKER", json!({})).await?["status"],
        "completed"
    );
    std::fs::write(f.root.join("sample.txt"), "staged")?;
    worktrees::git(&f.root, &["add", "sample.txt"], None).await?;
    std::fs::write(f.root.join("sample.txt"), "unstaged")?;
    std::fs::write(f.root.join("extra.txt"), "untracked")?;
    let staged = worktrees::git(&f.root, &["diff", "--cached"], None).await?;
    let calls = f.count();
    let request = json!({"action":"handoff","isolation":"worktree","transfer_changes":true});
    let preview = f.preview("source", &request).await?;
    let into = f
        .execute("source", &request, &preview, "dirty-into")
        .await?;
    let target = PathBuf::from(into["workspace"].as_str().unwrap());
    assert_eq!(
        std::fs::read_to_string(target.join("sample.txt"))?,
        "unstaged"
    );
    assert_eq!(
        std::fs::read_to_string(target.join("extra.txt"))?,
        "untracked"
    );
    assert_eq!(
        worktrees::git(&target, &["diff", "--cached"], None).await?,
        staged
    );
    assert_eq!(std::fs::read_to_string(f.root.join("sample.txt"))?, "base");
    assert!(!f.root.join("extra.txt").exists());
    assert!(
        worktrees::git(&f.root, &["status", "--porcelain"], None)
            .await?
            .is_empty()
    );
    assert_eq!(f.count(), calls, "handoff must never call the model");
    f.change(
        "source",
        &json!({"action":"handoff","isolation":"shared","transfer_changes":true}),
        "dirty-back",
    )
    .await?;
    assert_eq!(
        std::fs::read_to_string(f.root.join("sample.txt"))?,
        "unstaged"
    );
    assert_eq!(
        std::fs::read_to_string(f.root.join("extra.txt"))?,
        "untracked"
    );
    assert_eq!(
        worktrees::git(&f.root, &["diff", "--cached"], None).await?,
        staged
    );
    assert!(
        worktrees::git(&target, &["status", "--porcelain"], None)
            .await?
            .is_empty()
    );
    let into_again = f.change("source", &request, "dirty-again").await?;
    assert_eq!(
        into_again["workspace"], into["workspace"],
        "reuse the validated associated checkout"
    );
    assert_eq!(
        std::fs::read_to_string(target.join("extra.txt"))?,
        "untracked"
    );
    let refs = worktrees::git(
        &f.root,
        &["for-each-ref", "--format=%(refname)", "refs/nexus/handoff/"],
        None,
    )
    .await?;
    assert_eq!(
        String::from_utf8(refs)?.lines().count(),
        3,
        "every transfer has a durable staging+worktree backup"
    );
    stop(&mut f.child).await?;
    Ok(())
}

#[tokio::test]
async fn official_forks_rewind_and_worktree_handoffs_preserve_audit_context_permissions_and_files()
-> Result<()> {
    let mut f = Fixture::new().await?;
    let first = f.run("source", "FIRST_MARKER", json!({})).await?;
    assert_eq!(first["status"], "completed", "{first}");
    let second = f.run("source", "SECOND_MARKER", json!({})).await?;
    assert_eq!(second["status"], "completed");
    let original = f.get("threads/source").await?;
    let audit = f.audit()?;
    let binding = f.store.entity("kernel_thread", "source")?.unwrap();
    let original_rollout = std::fs::read(binding["rollout"].as_str().unwrap())?;
    let request = json!({"action":"fork","isolation":"shared"});
    let preview = f.preview("source", &request).await?;
    let fork = f.execute("source", &request, &preview, "fork-full").await?;
    let child = fork["thread_id"].as_str().unwrap();
    assert_eq!(f.count(), 2);
    assert_eq!(audit, f.audit()?);
    assert_eq!(binding, f.store.entity("kernel_thread", "source")?.unwrap());
    assert_eq!(
        original["messages"],
        f.get(&format!("threads/{child}")).await?["messages"]
    );
    assert_eq!(
        fork,
        f.execute("source", &request, &preview, "fork-full").await?
    );
    assert_eq!(
        f.get("runtime/sessions?limit=100").await?["sessions"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "completed retries cannot fork twice"
    );
    assert!(!f.post("threads/source/workflow",&json!({"request":request,"digest":"changed","operation_id":"fork-full","reviewed":true})).await?.0);
    let edit = f.run(child, "EDIT_WITH_APPROVAL", json!({})).await?;
    assert_eq!(edit["status"], "completed", "{edit}");
    assert_eq!(
        std::fs::read_to_string(f.root.join("sample.txt"))?,
        "approved-change"
    );
    assert!(
        f.store
            .calls(edit["id"].as_str().unwrap())?
            .iter()
            .any(|call| call["name"] == "apply_patch" && call["result"]["ok"] == true)
    );
    let request = json!({"action":"fork","isolation":"shared","before_run_id":second["id"]});
    let cut = f.change("source", &request, "fork-cut").await?;
    assert_eq!(
        f.get(&format!("threads/{}", cut["thread_id"].as_str().unwrap()))
            .await?["messages"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let audit = f.audit()?;
    let requests = f.count();
    f.change(
        "source",
        &json!({"action":"revert","isolation":"shared","before_run_id":second["id"]}),
        "rewind",
    )
    .await?;
    assert_eq!(audit, f.audit()?);
    assert_eq!(f.count(), requests);
    assert_eq!(
        original_rollout,
        std::fs::read(binding["rollout"].as_str().unwrap())?
    );
    assert_eq!(f.store.messages("source")?.len(), 4);
    assert_eq!(
        f.get("threads/source").await?["messages"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let (ok, completed) = f
        .post(
            &format!("runs/{}/resume", second["id"].as_str().unwrap()),
            &json!({}),
        )
        .await?;
    assert!(ok);
    assert_eq!(
        completed["run_id"], second["id"],
        "completed resume remains an idempotent read"
    );
    assert_eq!(requests, f.count());
    assert_eq!(audit, f.audit()?);
    f.restart().await?;
    let resumed = f.run("source", "AFTER_REWIND", json!({})).await?;
    assert_eq!(resumed["status"], "completed");
    assert_eq!(resumed["parent_id"], second["id"]);
    let context = f.state.requests.lock().unwrap().last().unwrap().to_string();
    assert!(context.contains("FIRST_MARKER"));
    assert!(context.contains("AFTER_REWIND"));
    assert!(!context.contains("SECOND_MARKER"), "{context}");
    assert_eq!(
        f.get("threads/source").await?["messages"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let count = f.count();
    let audit = f.audit()?;
    let into = f
        .change(
            "source",
            &json!({"action":"handoff","isolation":"worktree"}),
            "into-tree",
        )
        .await?;
    let root = PathBuf::from(into["workspace"].as_str().unwrap());
    assert_eq!(std::fs::read_to_string(root.join("sample.txt"))?, "base");
    assert_eq!(
        std::fs::read_to_string(f.root.join("sample.txt"))?,
        "approved-change"
    );
    let item = f
        .store
        .entity("worktree_binding", "default:source")?
        .unwrap();
    assert_eq!(item["manager"], "codex");
    assert!(root.starts_with(f.data.join("worktrees")));
    assert_ne!(root.parent(), Some(f.data.join("worktrees").as_path()));
    let detail = f.get("threads/source").await?;
    assert_eq!(detail["run_options"]["workspace"], into["workspace"]);
    assert_eq!(detail["run_options"]["isolation"], "worktree");
    assert_eq!(
        f.get("threads/source/session").await?["thread"]["cwd"],
        into["workspace"]
    );
    assert_eq!(audit, f.audit()?);
    assert_eq!(count, f.count());
    let tree_run = f
        .run(
            "source",
            "READ_AFTER_HANDOFF",
            json!({"isolation":"worktree"}),
        )
        .await?;
    assert_eq!(tree_run["status"], "completed", "{tree_run}");
    assert_eq!(tree_run["request"]["workspace"], into["workspace"]);
    assert!(
        f.store
            .calls(tree_run["id"].as_str().unwrap())?
            .iter()
            .any(|call| call["name"] == "read_file" && call["result"]["ok"] == true)
    );
    let count = f.count();
    let audit = f.audit()?;
    let check = f.get("runtime/worktrees/default:source").await?;
    assert!(
        !f.post(
            "runtime/worktrees/default:source",
            &json!({"action":"remove","digest":check["digest"]})
        )
        .await?
        .0,
        "an adopted checkout cannot be removed behind its chat"
    );
    f.change(
        "source",
        &json!({"action":"handoff","isolation":"shared"}),
        "back-to-project",
    )
    .await?;
    assert!(root.exists());
    assert_eq!(
        f.store
            .entity("worktree_binding", "default:source")?
            .unwrap()["status"],
        "retained"
    );
    let mut adopted = f
        .store
        .entity("worktree_binding", "default:source")?
        .unwrap();
    adopted["id"] = json!("default:other-owner");
    f.store
        .put("worktree_binding", "default:other-owner", adopted)?;
    f.store.put(
        "thread",
        "other-owner",
        json!({"id":"other-owner","workspace_id":"default","isolation":"worktree"}),
    )?;
    let shared = f.get("runtime/worktrees/default:source").await?;
    assert!(
        !f.post(
            "runtime/worktrees/default:source",
            &json!({"action":"remove","digest":shared["digest"]})
        )
        .await?
        .0,
        "all chat bindings must be checked before deleting a shared checkout"
    );
    f.store.delete("thread", "other-owner")?;
    f.store.delete("worktree_binding", "default:other-owner")?;
    assert_eq!(audit, f.audit()?);
    assert_eq!(count, f.count());
    let check = f.get("runtime/worktrees/default:source").await?;
    let (ok, value) = f
        .post(
            "runtime/worktrees/default:source",
            &json!({"action":"remove","digest":check["digest"]}),
        )
        .await?;
    ensure!(ok, "{value}");
    assert!(!root.exists());
    assert_eq!(
        std::fs::read_to_string(f.root.join("sample.txt"))?,
        "approved-change"
    );
    stop(&mut f.child).await?;
    Ok(())
}

#[tokio::test]
async fn workflow_previews_reject_dirty_drafts_terminals_and_pending_inputs_but_allow_delivered_history()
-> Result<()> {
    let mut f = Fixture::new().await?;
    f.run("source", "GUARDS", json!({})).await?;
    let request = json!({"action":"fork","isolation":"shared"});
    let key = codex_workbench::types::sha(
        json!(["default", "source", f.root, "editor"])
            .to_string()
            .as_bytes(),
    );
    f.store.put(
        "draft",
        &key,
        json!({"data":[{"content":"unsaved","saved":"base"}]}),
    )?;
    assert!(
        !f.post(
            "threads/source/workflow/preview",
            &json!({"request":request})
        )
        .await?
        .0
    );
    f.store.delete("draft", &key)?;
    f.store.put(
        "user_input",
        "queued",
        json!({"thread_id":"source","status":"pending"}),
    )?;
    assert!(
        !f.post(
            "threads/source/workflow/preview",
            &json!({"request":request})
        )
        .await?
        .0
    );
    f.store.put(
        "user_input",
        "queued",
        json!({"thread_id":"source","status":"accepted"}),
    )?;
    let (ok, terminal) = f
        .post(
            "runtime/projects/default/dev/terminals?thread_id=source",
            &json!({"root":f.root,"request_id":"workflow-terminal"}),
        )
        .await?;
    ensure!(ok, "{terminal}");
    assert!(
        !f.post(
            "threads/source/workflow/preview",
            &json!({"request":request})
        )
        .await?
        .0
    );
    let response = f
        .client
        .delete(format!(
            "{}/api/runtime/projects/default/dev/terminals/{}?thread_id=source",
            f.address,
            terminal["id"].as_str().unwrap()
        ))
        .json(&json!({"root":f.root}))
        .send()
        .await?;
    assert!(response.status().is_success());
    f.preview("source", &request).await?;
    assert_eq!(f.count(), 1);
    assert!(f.store.entities("workflow_operation")?.is_empty());
    stop(&mut f.child).await?;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn failed_checkout_preparation_keeps_a_durable_unknown_operation_and_never_retries_after_restart()
-> Result<()> {
    let mut f = Fixture::new().await?;
    f.run("source", "FAULT_SOURCE", json!({})).await?;
    let request = json!({"action":"handoff","isolation":"worktree"});
    let preview = f.preview("source", &request).await?;
    let foreign = f._temp.path().join("foreign");
    std::fs::create_dir(&foreign)?;
    std::os::unix::fs::symlink(&foreign, f.data.join("worktrees"))?;
    let body = json!({"request":request,"digest":preview["digest"],"reviewed":true,"operation_id":"checkout-fault"});
    let before = f.audit()?;
    let count = f.count();
    let (ok, _) = f.post("threads/source/workflow", &body).await?;
    assert!(!ok);
    assert_eq!(
        f.store
            .entity("workflow_operation", "checkout-fault")?
            .unwrap()["status"],
        "unknown"
    );
    assert_eq!(std::fs::read_dir(&foreign)?.count(), 0);
    std::fs::remove_file(f.data.join("worktrees"))?;
    f.restart().await?;
    assert!(!f.post("threads/source/workflow", &body).await?.0);
    assert!(
        !f.post(
            "runs/stream",
            &json!({"thread_id":"source","prompt":"do not restart an uncertain operation"})
        )
        .await?
        .0
    );
    assert_eq!(before, f.audit()?);
    assert_eq!(count, f.count());
    assert!(
        f.store
            .entity("worktree_binding", "default:source")?
            .is_none()
    );
    assert_eq!(
        f.get("threads/source/session").await?["bound"],
        true,
        "read-only investigation remains available"
    );
    stop(&mut f.child).await?;
    Ok(())
}

#[tokio::test]
async fn stale_previews_unknown_effects_and_abandoned_operations_cannot_be_laundered_or_replayed()
-> Result<()> {
    let mut f = Fixture::new().await?;
    let run = f.run("source", "GUARDED_SOURCE", json!({})).await?;
    let request = json!({"action":"fork","isolation":"shared"});
    let preview = f.preview("source", &request).await?;
    let mut thread = f.store.entity("thread", "source")?.unwrap();
    thread["title"] = json!("renamed after preview");
    f.store.put("thread", "source", thread)?;
    assert!(!f.post("threads/source/workflow",&json!({"request":request,"operation_id":"stale","digest":preview["digest"],"reviewed":true})).await?.0);
    assert!(f.store.entity("workflow_operation", "stale")?.is_none());
    let rid = run["id"].as_str().unwrap();
    let mut snapshot = run["runtime_snapshot"].clone();
    snapshot["progress"]["unknown"] = json!(["run_command:lost-call"]);
    let db = rusqlite::Connection::open(f.data.join("workbench.sqlite"))?;
    db.execute(
        "UPDATE runs SET snapshot=? WHERE id=?",
        rusqlite::params![snapshot.to_string(), rid],
    )?;
    assert!(
        !f.post(
            "threads/source/workflow/preview",
            &json!({"request":request})
        )
        .await?
        .0
    );
    assert!(
        !f.post(
            "threads/source/workflow/preview",
            &json!({"request":{"action":"revert","isolation":"shared","before_run_id":rid}})
        )
        .await?
        .0
    );
    db.execute(
        "UPDATE runs SET snapshot=? WHERE id=?",
        rusqlite::params![run["runtime_snapshot"].to_string(), rid],
    )?;
    let preview = f.preview("source", &request).await?;
    let digest = preview["digest"].clone();
    let fingerprint =
        codex_workbench::types::sha(json!(["source", request, digest]).to_string().as_bytes());
    f.store.put_entities(&[("workflow_operation".into(),"crash-fixture".into(),json!({"id":"crash-fixture","source_thread_id":"source","target_thread_id":"reserved-child","status":"executing","fingerprint":fingerprint,"preview":preview})),("workflow_lock".into(),"source".into(),json!({"operation_id":"crash-fixture","status":"executing"}))])?;
    let audit = f.audit()?;
    let count = f.count();
    f.restart().await?;
    assert!(!f.post("threads/source/workflow",&json!({"request":request,"digest":digest,"operation_id":"crash-fixture","reviewed":true})).await?.0);
    assert!(
        !f.post(
            "threads/source/workflow/preview",
            &json!({"request":request})
        )
        .await?
        .0
    );
    assert!(
        !f.post(
            "runs/stream",
            &json!({"thread_id":"source","prompt":"must not infer"})
        )
        .await?
        .0
    );
    assert_eq!(audit, f.audit()?);
    assert_eq!(count, f.count());
    assert_eq!(
        f.store
            .entity("workflow_operation", "crash-fixture")?
            .unwrap()["status"],
        "executing"
    );
    assert!(
        !f.get("threads/source/workflow").await?["operations"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    stop(&mut f.child).await?;
    Ok(())
}

#[tokio::test]
async fn fork_inherits_objective_constraints_and_new_explicit_budget_without_copying_old_usage()
-> Result<()> {
    let mut f = Fixture::new().await?;
    let criterion = json!({"description":"required file","kind":"file_contains","path":"required.txt","expected":"PASS"});
    let original = f
        .run(
            "source",
            "OBJECTIVE",
            json!({"acceptance":[criterion],"review":true}),
        )
        .await?;
    assert_ne!(original["status"], "completed");
    assert_eq!(f.count(), 2);
    let before = f.audit()?;
    let count = f.count();
    let fork = f
        .change(
            "source",
            &json!({"action":"fork","isolation":"shared"}),
            "objective-fork",
        )
        .await?;
    assert_eq!(before, f.audit()?);
    assert_eq!(count, f.count());
    let next = f
        .run(
            fork["thread_id"].as_str().unwrap(),
            "DO_NOT_DROP_CRITERIA",
            json!({"acceptance":[],"budget_tokens":80000}),
        )
        .await?;
    assert_ne!(next["status"], "completed");
    assert_eq!(f.count(), count + 2);
    assert_eq!(
        next["request"]["acceptance"],
        original["request"]["acceptance"]
    );
    assert_eq!(next["request"]["budget_tokens"], 80000);
    assert_eq!(next["request"]["review"], true);
    assert_eq!(f.store.run(original["id"].as_str().unwrap())?, original);
    f.change(
        "source",
        &json!({"action":"revert","isolation":"shared","before_run_id":original["id"]}),
        "failed-rewind",
    )
    .await?;
    let count = f.count();
    assert!(
        !f.post(
            &format!("runs/{}/resume", original["id"].as_str().unwrap()),
            &json!({"budget_tokens":100000})
        )
        .await?
        .0,
        "hidden failed runs cannot replay through resume"
    );
    assert_eq!(count, f.count());
    stop(&mut f.child).await?;
    Ok(())
}

#[tokio::test]
async fn remote_handoff_copies_native_context_and_git_staging_between_two_real_hosts_without_replay()
-> Result<()> {
    use base64::Engine;
    let mut source = Fixture::new().await?;
    let mut target = Fixture::new().await?;
    for host in [&source, &target] {
        let config = host.get("model-settings").await?;
        let response=host.client.put(format!("{}/api/model-settings",host.address)).json(&json!({"model":"fixture","provider":"fixture","base_url":config["base_url"],"protocol":"chat","output_tokens":4096,"context_tokens":32000,"supports_images":true})).send().await?;
        ensure!(response.status().is_success(), "image config failed");
    }
    source
        .run("source-remote-chat", "REMOTE_CONTEXT_ORIGIN", json!({}))
        .await?;
    let jpeg =
        base64::engine::general_purpose::STANDARD.encode(include_bytes!("fixtures/computer.jpg"));
    let(ok,attached)=source.post("runtime/projects/default/dev/attachments",&json!({"thread_id":"source-remote-chat","files":[{"name":"portable.jpg","data":jpeg},{"name":"portable-context.txt","data":base64::engine::general_purpose::STANDARD.encode(b"IMMUTABLE_ATTACHMENT_CONTEXT")}]})).await?;
    ensure!(ok, "{attached}");
    let refs = attached["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| json!({"id":item["id"]}))
        .collect::<Vec<_>>();
    source
        .run(
            "source-remote-chat",
            "REMOTE_ATTACHMENT_CONTEXT",
            json!({"attachments":refs}),
        )
        .await?;
    // The native history must remain portable without source attachment files.
    for attachment in attached["attachments"].as_array().unwrap() {
        std::fs::remove_file(
            source
                .data
                .join("attachments")
                .join(format!("{}.data", attachment["id"].as_str().unwrap())),
        )?;
    }
    std::fs::write(source.root.join("sample.txt"), "staged 中文")?;
    worktrees::git(&source.root, &["add", "sample.txt"], None).await?;
    std::fs::write(source.root.join("sample.txt"), "working 中文")?;
    std::fs::write(source.root.join("untracked.bin"), [0, 1, 2, 3, 255])?;
    let source_index =
        worktrees::git(&source.root, &["diff", "--cached", "--binary"], None).await?;
    let source_working = worktrees::git(&source.root, &["diff", "--binary"], None).await?;
    stop(&mut target.child).await?;
    let token = "synthetic-remote-handoff-token-0123456789abcdef";
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
        .args(["--port", "0", "--workspace"])
        .arg(&target.root)
        .arg("--data")
        .arg(&target.data)
        .env("WORKBENCH_DESKTOP_TOKEN", token)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let line = tokio::time::timeout(
        Duration::from_secs(20),
        BufReader::new(child.stdout.take().unwrap())
            .lines()
            .next_line(),
    )
    .await??
    .unwrap();
    target.child = child;
    target.address = line.split('：').nth(1).unwrap().into();
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-workbench-desktop-token", token.parse()?);
    target.client = reqwest::Client::builder()
        .no_proxy()
        .default_headers(headers)
        .timeout(Duration::from_secs(100))
        .build()?;
    let target_identity = target.get("host-identity").await?;
    let hosts = source.get("remote-hosts").await?;
    let (ok,created)=source.post("remote-hosts",&json!({"revision":hosts["revision"],"profile":{"name":"Second real local host","transport":"https","url":target.address,"token":token,"expected_host_id":target_identity["host_id"]}})).await?;
    ensure!(ok, "{created}");
    let profile = created["profile"]["id"].as_str().unwrap();
    let (ok, connection) = source
        .post(
            &format!("remote-hosts/{profile}/connect"),
            &json!({"revision":created["revision"],"reviewed":true}),
        )
        .await?;
    ensure!(ok, "{connection}");
    let body = json!({"operation_id":"remote-handoff-once","profile_id":profile,"generation":connection["generation"],"target_project":"default","directory":"received-chat"});
    let mut prepared = None;
    for _ in 0..100 {
        let (ok, value) = source
            .post("threads/source-remote-chat/remote-handoff/preview", &body)
            .await?;
        if ok {
            prepared = Some(value);
            break;
        }
        ensure!(value["detail"] == "相关工作区仍在运行或收尾", "{value}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let prepared = prepared.context("source did not settle")?;
    assert!(!prepared.to_string().contains(token));
    assert!(prepared.get("payload").is_none());
    assert_eq!(target.count(), 0);
    let apply =
        json!({"operation_id":"remote-handoff-once","digest":prepared["digest"],"reviewed":true});
    let (ok, result) = source
        .post("threads/source-remote-chat/remote-handoff/execute", &apply)
        .await?;
    ensure!(ok, "{result}");
    assert_eq!(result["status"], "completed");
    assert_eq!(result["host_id"], target_identity["host_id"]);
    let root = PathBuf::from(result["root"].as_str().unwrap());
    assert_eq!(
        std::fs::read_to_string(root.join("sample.txt"))?,
        "working 中文"
    );
    assert_eq!(
        std::fs::read(root.join("untracked.bin"))?,
        [0, 1, 2, 3, 255]
    );
    assert_eq!(
        worktrees::git(&root, &["diff", "--cached", "--binary"], None).await?,
        source_index
    );
    assert_eq!(
        worktrees::git(&root, &["diff", "--binary"], None).await?,
        source_working
    );
    assert_eq!(
        std::fs::read_to_string(source.root.join("sample.txt"))?,
        "working 中文"
    );
    assert_eq!(
        worktrees::git(&source.root, &["diff", "--cached", "--binary"], None).await?,
        source_index
    );
    assert_eq!(source.count(), 2);
    assert_eq!(
        target.count(),
        0,
        "metadata copy/fork must not invoke a model"
    );
    let remote_thread = result["thread_id"].as_str().unwrap();
    let remote_project = result["project_id"].as_str().unwrap();
    let imported = target.get(&format!("threads/{remote_thread}")).await?;
    assert!(
        imported["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["content"]
                .as_str()
                .is_some_and(|content| content.contains("REMOTE_CONTEXT_ORIGIN")))
    );
    assert!(
        imported["messages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|message| message["run_id"].is_null())
    );
    let continued = target
        .run(
            remote_thread,
            "READ_AFTER_HANDOFF",
            json!({"workspace_id":remote_project,"workspace":root,"workspace_source":root}),
        )
        .await?;
    assert_eq!(continued["status"], "completed");
    assert!(
        target
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|request| request["messages"]
                .to_string()
                .contains("REMOTE_CONTEXT_ORIGIN")
                && request["messages"].to_string().contains("working 中文")),
        "real target model receives original native context and reads copied cwd"
    );
    {
        let received = target.state.requests.lock().unwrap();
        assert!(
            received.iter().any(|request| request["messages"]
                .to_string()
                .contains(&format!("data:image/jpeg;base64,{jpeg}"))
                && request["messages"]
                    .to_string()
                    .contains("IMMUTABLE_ATTACHMENT_CONTEXT")),
            "native history carries frozen pixels/text even after source data is removed"
        );
    }
    assert_eq!(
        target.store.entity("project", remote_project)?.unwrap()["folders"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "additional directory authority is not inherited"
    );
    let (ok, duplicate) = source
        .post("threads/source-remote-chat/remote-handoff/execute", &apply)
        .await?;
    ensure!(ok, "{duplicate}");
    assert_eq!(duplicate["thread_id"], result["thread_id"]);
    assert_eq!(target.store.entities("remote_handoff_import")?.len(), 1);
    let (ok, inspected) = source
        .post(
            "threads/source-remote-chat/remote-handoff/inspect",
            &json!({"operation_id":"remote-handoff-once"}),
        )
        .await?;
    ensure!(ok, "{inspected}");
    assert_eq!(inspected["status"], "completed");
    stop(&mut source.child).await?;
    stop(&mut target.child).await?;
    Ok(())
}

async fn stream_target_authenticated(target: &mut Fixture, token: &str) -> Result<()> {
    stop(&mut target.child).await?;
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
        .args(["--port", "0", "--workspace"])
        .arg(&target.root)
        .arg("--data")
        .arg(&target.data)
        .env("WORKBENCH_DESKTOP_TOKEN", token)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let line = tokio::time::timeout(
        Duration::from_secs(20),
        BufReader::new(child.stdout.take().unwrap())
            .lines()
            .next_line(),
    )
    .await??
    .context("target did not start")?;
    target.child = child;
    target.address = line.split('：').nth(1).context("target address")?.into();
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-workbench-desktop-token", token.parse()?);
    target.client = reqwest::Client::builder()
        .no_proxy()
        .default_headers(headers)
        .timeout(Duration::from_secs(100))
        .build()?;
    Ok(())
}
fn random_bytes(size: usize) -> Vec<u8> {
    let mut value = 0x7f4a7c15u32;
    (0..size)
        .map(|_| {
            value ^= value << 13;
            value ^= value >> 17;
            value ^= value << 5;
            value as u8
        })
        .collect()
}
#[tokio::test]
async fn stream_handoff_large_multi_root_submodule_and_cold_chunk_resume_preserve_native_context()
-> Result<()> {
    use base64::Engine;
    let mut source = Fixture::new().await?;
    let mut target = Fixture::new().await?;
    for host in [&source, &target] {
        let config = host.get("model-settings").await?;
        let response=host.client.put(format!("{}/api/model-settings",host.address)).json(&json!({"model":"fixture","provider":"fixture","base_url":config["base_url"],"protocol":"chat","output_tokens":4096,"context_tokens":32000,"supports_images":true})).send().await?;
        ensure!(response.status().is_success(), "stream image config failed");
    }
    let big = random_bytes(17_200_777);
    std::fs::write(source.root.join("history-large.bin"), &big)?;
    let sub = source.root.join("vendor/module");
    std::fs::create_dir_all(&sub)?;
    worktrees::git(
        &sub,
        &["-c", "init.templateDir=", "init", "--template="],
        None,
    )
    .await?;
    std::fs::write(sub.join("inside.txt"), "submodule base")?;
    worktrees::git(&sub, &["add", "inside.txt"], None).await?;
    worktrees::git(
        &sub,
        &[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@localhost",
            "commit",
            "-m",
            "submodule",
        ],
        None,
    )
    .await?;
    std::fs::write(
        source.root.join(".gitmodules"),
        "[submodule \"fixture\"]\n path = vendor/module\n url = ssh://never-contact.invalid/private\n",
    )?;
    worktrees::git(
        &source.root,
        &["add", "history-large.bin", "vendor/module", ".gitmodules"],
        None,
    )
    .await?;
    worktrees::git(
        &source.root,
        &[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@localhost",
            "commit",
            "-m",
            "large history and local submodule",
        ],
        None,
    )
    .await?;
    source
        .run("stream-source", "STREAM_NATIVE_CONTEXT", json!({}))
        .await?;
    let jpeg =
        base64::engine::general_purpose::STANDARD.encode(include_bytes!("fixtures/computer.jpg"));
    let(ok,attached)=source.post("runtime/projects/default/dev/attachments",&json!({"thread_id":"stream-source","files":[{"name":"stream-portable.jpg","data":jpeg},{"name":"stream-context.txt","data":base64::engine::general_purpose::STANDARD.encode(b"STREAM_FROZEN_ATTACHMENT_TEXT")}]})).await?;
    ensure!(ok, "{attached}");
    let refs = attached["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| json!({"id":v["id"]}))
        .collect::<Vec<_>>();
    source
        .run(
            "stream-source",
            "STREAM_ATTACHMENT_CONTEXT",
            json!({"attachments":refs}),
        )
        .await?;
    for attachment in attached["attachments"].as_array().unwrap() {
        std::fs::remove_file(
            source
                .data
                .join("attachments")
                .join(format!("{}.data", attachment["id"].as_str().unwrap())),
        )?;
    }
    let ordinary = source.root.parent().unwrap().join("ordinary");
    std::fs::create_dir_all(ordinary.join("sub"))?;
    std::fs::write(ordinary.join("notes.txt"), "SECONDARY_DIRECTORY_CONTENT")?;
    std::fs::write(
        ordinary.join(".env.secret"),
        "NEVER_TRANSFER_RAW_CREDENTIAL",
    )?;
    #[cfg(unix)]
    std::os::unix::fs::symlink("../notes.txt", ordinary.join("sub/relative-link"))?;
    let second_git = source.root.parent().unwrap().join("second-git");
    std::fs::create_dir(&second_git)?;
    worktrees::git(&second_git, &["init", "--template="], None).await?;
    std::fs::write(second_git.join("extra.txt"), "base")?;
    worktrees::git(&second_git, &["add", "extra.txt"], None).await?;
    worktrees::git(
        &second_git,
        &[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@localhost",
            "commit",
            "-m",
            "second root",
        ],
        None,
    )
    .await?;
    std::fs::write(second_git.join("extra.txt"), "staged")?;
    worktrees::git(&second_git, &["add", "extra.txt"], None).await?;
    std::fs::write(second_git.join("extra.txt"), "working")?;
    let mut project = source.store.entity("project", "default")?.unwrap();
    project["folders"] = json!([{"id":"primary","path":source.root},{"id":"ordinary","path":ordinary},{"id":"second-git","path":second_git}]);
    project["primary_folder_id"] = json!("primary");
    source.store.put("project", "default", project)?;
    std::fs::write(source.root.join("sample.txt"), "STAGED_TRANSFER")?;
    worktrees::git(&source.root, &["add", "sample.txt"], None).await?;
    std::fs::write(source.root.join("sample.txt"), "WORKING_TRANSFER")?;
    std::fs::write(
        source.root.join("large-untracked.bin"),
        random_bytes(2_100_123),
    )?;
    std::fs::write(sub.join("inside.txt"), "submodule staged")?;
    worktrees::git(&sub, &["add", "inside.txt"], None).await?;
    std::fs::write(sub.join("inside.txt"), "submodule working")?;
    let original_index =
        worktrees::git(&source.root, &["diff", "--cached", "--binary"], None).await?;
    let token = "synthetic-stream-host-token-0123456789abcdef";
    stream_target_authenticated(&mut target, token).await?;
    let identity = target.get("host-identity").await?;
    let hosts = source.get("remote-hosts").await?;
    let(ok,created)=source.post("remote-hosts",&json!({"revision":hosts["revision"],"profile":{"name":"stream target","transport":"https","url":target.address,"token":token,"expected_host_id":identity["host_id"]}})).await?;
    ensure!(ok, "{created}");
    let profile = created["profile"]["id"].as_str().unwrap().to_owned();
    let (ok, connection) = source
        .post(
            &format!("remote-hosts/{profile}/connect"),
            &json!({"revision":created["revision"],"reviewed":true}),
        )
        .await?;
    ensure!(ok, "{connection}");
    let op = "stream-large-multi-cold";
    let base = "threads/stream-source/remote-handoff/stream";
    let request = json!({"operation_id":op,"profile_id":profile,"generation":connection["generation"],"target_project":"default","directory":"stream-received"});
    let mut prepared = None;
    for _ in 0..100 {
        let (ok, value) = source.post(&format!("{base}/preview"), &request).await?;
        if ok {
            prepared = Some(value);
            break;
        }
        ensure!(
            value["detail"]
                .as_str()
                .is_some_and(|s| s.contains("运行或收尾")),
            "{value}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let prepared = prepared.context("stream preview did not settle")?;
    assert_eq!(
        prepared["target_preview"]["roots"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert!(prepared["target_preview"]["total_bytes"].as_u64().unwrap() > 17_000_000);
    assert!(!prepared.to_string().contains(token));
    assert!(prepared.get("manifest").is_none());
    let mut saved = source
        .store
        .entity("remote_handoff_stream_source", op)?
        .unwrap();
    let receiver = json!({"operation_id":op,"source_host":saved["manifest"]["source_host"],"manifest_digest":saved["manifest_digest"],"manifest":saved["manifest"],"target_project":"default","directory":"stream-received","digest":saved["target_preview"]["digest"],"reviewed":true});
    let (ok, receiving) = target
        .post("remote-handoff/stream/prepare", &receiver)
        .await?;
    ensure!(ok, "{receiving}");
    let first = receiving["missing"][0].clone();
    let blob = first["blob"].as_str().unwrap();
    let n = first["index"].as_u64().unwrap() as usize;
    let bytes = std::fs::read(
        source
            .data
            .join("remote-handoff-stream/source")
            .join(op)
            .join(blob),
    )?;
    let part = &bytes[n * 1_000_000..((n + 1) * 1_000_000).min(bytes.len())];
    let chunk = json!({"operation_id":op,"manifest_digest":saved["manifest_digest"],"source_host":saved["manifest"]["source_host"],"blob":blob,"index":n,"data":base64::engine::general_purpose::STANDARD.encode(part)});
    let (ok, result) = target.post("remote-handoff/stream/chunk", &chunk).await?;
    ensure!(ok, "{result}");
    assert!(
        target.post("remote-handoff/stream/chunk", &chunk).await?.0,
        "duplicate identical chunk is idempotent"
    );
    let mut bad = chunk.clone();
    bad["data"] = json!(base64::engine::general_purpose::STANDARD.encode(b"bad"));
    assert!(!target.post("remote-handoff/stream/chunk", &bad).await?.0);
    bad = chunk.clone();
    bad["source_host"] = json!("wrong-host");
    assert!(!target.post("remote-handoff/stream/chunk", &bad).await?.0);
    assert!(
        !target
            .post("remote-handoff/stream/verify", &receiver)
            .await?
            .0,
        "missing chunks do not import"
    );
    assert!(!target.root.join("stream-received").exists());
    saved["status"] = json!("uploading");
    saved["phase"] = json!("uploading");
    source
        .store
        .put("remote_handoff_stream_source", op, saved)?;
    source.store.put(
        "remote_handoff_lock",
        "stream-source",
        json!({"status":"uploading","operation_id":op}),
    )?;
    source.restart().await?;
    stream_target_authenticated(&mut target, token).await?;
    let hosts = source.get("remote-hosts").await?;
    let mut changed = hosts["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == profile)
        .unwrap()
        .clone();
    changed["url"] = json!(target.address);
    changed["token"] = json!(token);
    let response = source
        .client
        .put(format!("{}/api/remote-hosts/{profile}", source.address))
        .json(&json!({"revision":hosts["revision"],"profile":changed}))
        .send()
        .await?;
    let status = response.status();
    let changed: Value = response.json().await?;
    ensure!(status.is_success(), "{changed}");
    let (ok, reconnected) = source
        .post(
            &format!("remote-hosts/{profile}/connect"),
            &json!({"revision":changed["revision"],"reviewed":true}),
        )
        .await?;
    ensure!(ok, "{reconnected}");
    let cold = source.get(&format!("{base}/operations/{op}")).await?;
    assert_eq!(cold["status"], "paused");
    let (ok, observed) = source
        .post(
            &format!("{base}/inspect"),
            &json!({"operation_id":op,"generation":reconnected["generation"]}),
        )
        .await?;
    ensure!(ok, "{observed}");
    assert_eq!(observed["observed"]["status"], "receiving");
    assert_eq!(
        observed["observed"]["missing"].as_array().unwrap().len() + 1,
        receiving["missing"].as_array().unwrap().len()
    );
    let apply = json!({"operation_id":op,"digest":prepared["digest"],"reviewed":true,"generation":reconnected["generation"]});
    source.store.put(
        "remote_handoff_lock",
        "stream-source",
        json!({"status":"unknown","operation_id":"foreign-operation"}),
    )?;
    assert!(
        !source.post(&format!("{base}/resume"), &apply).await?.0,
        "resume cannot bypass another unknown-operation lock"
    );
    source.store.put(
        "remote_handoff_lock",
        "stream-source",
        json!({"status":"paused","operation_id":op}),
    )?;
    let mut stale_generation = apply.clone();
    stale_generation["generation"] = connection["generation"].clone();
    assert!(
        !source
            .post(&format!("{base}/resume"), &stale_generation)
            .await?
            .0,
        "cold resume requires the new pinned generation"
    );
    let (ok, result) = source.post(&format!("{base}/resume"), &apply).await?;
    ensure!(ok, "{result}");
    assert_eq!(result["status"], "completed");
    assert_eq!(result["folders"].as_array().unwrap().len(), 3);
    let root = PathBuf::from(result["root"].as_str().unwrap());
    assert_eq!(std::fs::read(root.join("history-large.bin"))?, big);
    assert_eq!(
        std::fs::read_to_string(root.join("sample.txt"))?,
        "WORKING_TRANSFER"
    );
    assert_eq!(
        worktrees::git(&root, &["diff", "--cached", "--binary"], None).await?,
        original_index
    );
    assert_eq!(
        std::fs::metadata(root.join("large-untracked.bin"))?.len(),
        2_100_123
    );
    let aux = PathBuf::from(result["folders"][1]["path"].as_str().unwrap());
    assert_eq!(
        std::fs::read_to_string(aux.join("notes.txt"))?,
        "SECONDARY_DIRECTORY_CONTENT"
    );
    assert!(!aux.join(".env.secret").exists());
    #[cfg(unix)]
    assert_eq!(
        std::fs::read_link(aux.join("sub/relative-link"))?,
        Path::new("../notes.txt")
    );
    assert_eq!(
        std::fs::read_to_string(root.join("vendor/module/inside.txt"))?,
        "submodule working"
    );
    assert_eq!(
        std::fs::read_to_string(source.root.join("sample.txt"))?,
        "WORKING_TRANSFER"
    );
    assert_eq!(
        worktrees::git(&source.root, &["diff", "--cached", "--binary"], None).await?,
        original_index
    );
    assert_eq!(
        target.count(),
        0,
        "metadata import does not invoke a provider"
    );
    let thread = result["thread_id"].as_str().unwrap();
    let target_project = result["project_id"].as_str().unwrap();
    let imported = target.get(&format!("threads/{thread}")).await?;
    assert!(
        imported["messages"]
            .to_string()
            .contains("STREAM_NATIVE_CONTEXT")
    );
    let continued = target
        .run(
            thread,
            "READ_AFTER_HANDOFF",
            json!({"workspace_id":target_project,"workspace":root,"workspace_source":root}),
        )
        .await?;
    assert_eq!(continued["status"], "completed");
    assert!(
        target
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|request| request["messages"]
                .to_string()
                .contains(&format!("data:image/jpeg;base64,{jpeg}"))
                && request["messages"]
                    .to_string()
                    .contains("STREAM_FROZEN_ATTACHMENT_TEXT")),
        "v2 native context preserves immutable pixels/text after source attachment bytes were removed"
    );
    let (ok, repeated) = source.post(&format!("{base}/resume"), &apply).await?;
    ensure!(ok, "{repeated}");
    assert_eq!(repeated["thread_id"], result["thread_id"]);
    assert_eq!(
        target.store.entities("remote_handoff_stream_import")?.len(),
        1
    );
    // A cold native-fork claim is qualitatively different from missing chunks:
    // never resume/import it. An operator may keep the uncertain remote effects
    // and explicitly unblock source work, with an audited decision, not replay.
    let uncertain = "stream-manual-unknown";
    let mut source_claim = source
        .store
        .entity("remote_handoff_stream_source", op)?
        .unwrap();
    source_claim["id"] = json!(uncertain);
    source_claim["status"] = json!("unknown");
    source_claim["phase"] = json!("import-requested");
    source.store.put(
        "remote_handoff_stream_source",
        uncertain,
        source_claim.clone(),
    )?;
    source.store.put(
        "remote_handoff_lock",
        "stream-source",
        json!({"status":"unknown","operation_id":uncertain}),
    )?;
    let mut target_claim = target
        .store
        .entity("remote_handoff_stream_import", op)?
        .unwrap();
    target_claim["id"] = json!(uncertain);
    target_claim["status"] = json!("executing");
    target_claim["phase"] = json!("native-fork-requested");
    target
        .store
        .put("remote_handoff_stream_import", uncertain, target_claim)?;
    let blocked = json!({"operation_id":uncertain,"digest":source_claim["digest"],"reviewed":true,"generation":reconnected["generation"]});
    assert!(!source.post(&format!("{base}/resume"), &blocked).await?.0);
    let claim_before = target.store.entities("kernel_thread")?.len();
    let resolution = json!({"operation_id":uncertain,"generation":reconnected["generation"],"reviewed":true,"note":"已在临时目标主机核对并保留所有不确定结果；仅解除源任务锁"});
    assert!(
        !source
            .post(&format!("{base}/resolve"), &resolution)
            .await?
            .0,
        "unknown effects cannot be falsely declared absent"
    );
    let mut resolution = resolution;
    resolution["retain_unknown_effects"] = json!(true);
    let (ok, resolved) = source.post(&format!("{base}/resolve"), &resolution).await?;
    ensure!(ok, "{resolved}");
    assert_eq!(resolved["status"], "resolved-retained-effects");
    assert_eq!(resolved["resolution"]["replayed"], false);
    assert_eq!(target.store.entities("kernel_thread")?.len(), claim_before);
    assert_eq!(
        target
            .store
            .entity("remote_handoff_stream_import", uncertain)?
            .unwrap()["status"],
        "unknown"
    );
    stop(&mut source.child).await?;
    stop(&mut target.child).await?;
    Ok(())
}
