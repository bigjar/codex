//! Opt-in replay of terminal evidence. Recorded tools are never dispatched.
use super::*;
use anyhow::Context;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path},
};

#[derive(Deserialize)]
struct Call {
    id: String,
    tool: String,
    args: Value,
    result: Value,
    parent: Option<String>,
}

#[derive(Deserialize)]
struct Entity {
    kind: String,
    id: String,
    value: Value,
}

#[derive(Deserialize)]
struct Archive {
    slot: String,
    run_id: String,
    old_status: String,
    request: RunRequest,
    baseline: BTreeMap<String, String>,
    final_tree: BTreeMap<String, String>,
    original_changes: BTreeMap<String, String>,
    calls: Vec<Call>,
    events: Vec<Value>,
    entities: Vec<Entity>,
    criteria: Vec<Value>,
    archived_unknown: Vec<String>,
    archived_verification: Value,
    negative_control: bool,
}

fn relative(name: &str) -> Result<&Path> {
    let path = Path::new(name);
    ensure!(
        !name.is_empty() && path.components().all(|p| matches!(p, Component::Normal(_))),
        "invalid fixture path"
    );
    Ok(path)
}

fn write_tree(root: &Path, files: &BTreeMap<String, String>) -> Result<()> {
    for (name, encoded) in files {
        let path = root.join(relative(name)?);
        fs::create_dir_all(path.parent().context("missing parent")?)?;
        fs::write(path, STANDARD.decode(encoded)?)?;
    }
    Ok(())
}

fn relocate(value: &mut Value, old: &str, new: &str) {
    match value {
        Value::String(s) if s.contains(old) => *s = s.replace(old, new),
        Value::Array(items) => items.iter_mut().for_each(|v| relocate(v, old, new)),
        Value::Object(map) => map.values_mut().for_each(|v| relocate(v, old, new)),
        _ => {}
    }
}

async fn replay(mut raw: Value) -> Result<Value> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("work");
    fs::create_dir(&root)?;
    let root = fs::canonicalize(root)?;
    let old = raw["original_root"]
        .as_str()
        .context("missing archived workspace")?
        .to_owned();
    ensure!(
        Path::new(&old).is_absolute() && old != "/",
        "invalid archived workspace"
    );
    relocate(&mut raw, &old, root.to_str().context("non-UTF8 workspace")?);
    let archive: Archive = serde_json::from_value(raw)?;
    write_tree(&root, &archive.baseline)?;
    let app = Workbench::open(temp.path().join("state"), root.clone())?;
    let rid = app.store.create_run(&archive.request, None)?;
    let mut capabilities = Value::Null;
    for mut entry in archive.entities {
        let id = if entry.id == archive.run_id {
            &rid
        } else {
            &entry.id
        };
        relocate(&mut entry.value, &archive.run_id, &rid);
        if entry.kind == "run_capabilities" && id == &rid {
            capabilities = entry.value.clone();
        }
        app.store.put(&entry.kind, id, entry.value)?;
    }
    let model = app.model.lock().await.clone();
    let ctx = Arc::new(RunContext {
        #[cfg(feature = "app-server")]
        control: Mutex::new(None),
        app,
        rid,
        request: archive.request,
        root,
        agent_id: None,
        cancel: CancellationToken::new(),
        run_cancel: CancellationToken::new(),
        started: Instant::now(),
        progress: Default::default(),
        observed: Default::default(),
        mutations: Default::default(),
        grants: Default::default(),
        criteria: Arc::new(Mutex::new(archive.criteria)),
        model,
        budget: Default::default(),
        limit_reason: Default::default(),
        used_tokens: Default::default(),
        capabilities,
    });
    // Snapshot the original bytes before installing the actual end-of-run file tree.
    crate::deliveries::begin(&ctx).await?;
    for name in archive
        .baseline
        .keys()
        .filter(|p| !archive.final_tree.contains_key(*p))
    {
        fs::remove_file(ctx.root.join(relative(name)?))?;
    }
    write_tree(&ctx.root, &archive.final_tree)?;
    let mut calls = HashMap::new();
    for call in archive.calls {
        ctx.app.store.call_start(
            &ctx.rid,
            &call.id,
            &call.tool,
            &call.args,
            call.parent.as_deref(),
        )?;
        calls.insert(call.id.clone(), call);
    }
    let mut progress = Progress::default();
    for event in archive.events {
        if event["kind"] == "tool_call" {
            ctx.app.store.event(&ctx.rid, event)?;
            continue;
        }
        ensure!(event["kind"] == "tool_result", "unexpected fixture event");
        let id = event["call_id"].as_str().context("missing call ID")?;
        let call = calls
            .remove(id)
            .context("missing or duplicate tool result")?;
        progress.effect(&call.tool, &call.args, &call.result);
        ctx.app.store.call_finish(&ctx.rid, id, &call.result)?;
        ctx.app.store.event(&ctx.rid, event)?;
    }
    ensure!(calls.is_empty(), "archive contains unfinished calls");
    // Retain unknown effects from the durable checkpoint, including native call-ID keys.
    progress.unknown.extend(archive.archived_unknown);
    let mut verification = acceptance(
        &ctx.root,
        &ctx.app.data,
        &ctx.criteria.lock().await,
        &progress,
    );
    if let Some(review) = archive.archived_verification.get("review") {
        verification["review"] = review.clone();
    }
    let preliminary = status_before_delivery(&ctx, &progress, &verification)?;
    let pending = unfinished_work(&ctx)?;
    let failure_count = progress
        .failures
        .difference(&progress.probe_failures)
        .count();
    *ctx.progress.lock().await = progress;
    let terminal =
        finalize_with_delivery(&ctx, preliminary, "", json!({"verification":verification})).await?;
    let saved = ctx.app.store.run(&ctx.rid)?;
    ensure!(
        terminal["status"] == saved["status"],
        "history and terminal disagree"
    );
    let delivery = &terminal["delivery"];
    let changes: BTreeMap<_, _> = delivery["changes"]
        .as_array()
        .context("no final change set")?
        .iter()
        .map(|c| {
            Ok((
                c["path"].as_str().context("missing path")?.to_owned(),
                c["kind"]
                    .as_str()
                    .context("missing change kind")?
                    .to_owned(),
            ))
        })
        .collect::<Result<_>>()?;
    ensure!(
        delivery["limited"] == false && changes == archive.original_changes,
        "replay differs from recorded change set"
    );
    if archive.negative_control {
        ensure!(
            terminal["status"] == "needs_attention",
            "archived assertion failure was hidden"
        );
    }
    Ok(
        json!({"slot":archive.slot,"run_id":archive.run_id,"old_status":archive.old_status,"replayed_status":terminal["status"],
        "reason":terminal["result"],"verification":delivery["verification"],"unfinished_work":pending,
        "non_probe_failures_before_finalization":failure_count,"negative_control":archive.negative_control}),
    )
}

#[tokio::test]
#[ignore = "requires exported, isolated run evidence"]
async fn archived_closure() -> Result<()> {
    let input = std::env::var_os("NEXUS_CLOSURE_REPLAY_INPUT").context("missing replay input")?;
    let output =
        std::env::var_os("NEXUS_CLOSURE_REPLAY_OUTPUT").context("missing replay output")?;
    let cases: Vec<Value> = serde_json::from_slice(&fs::read(input)?)?;
    ensure!(!cases.is_empty(), "empty replay");
    let mut results = Vec::new();
    for case in cases {
        let slot = case["slot"].to_string();
        results.push(
            replay(case)
                .await
                .with_context(|| format!("replaying {slot}"))?,
        );
    }
    fs::write(output, serde_json::to_vec_pretty(&results)?)?;
    Ok(())
}
