#![allow(clippy::unwrap_used)] // Failed fixture invariants should fail the test.
use anyhow::Result;
use codex_workbench::{
    Workbench, deliveries,
    policy::Progress,
    runtime::{Budget, RunContext},
    tools,
    types::RunRequest,
    workspace::Scope,
};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Instant,
};
use tokio::sync::Mutex;

async fn fixture(permission: &str) -> Result<(tempfile::TempDir, Arc<RunContext>)> {
    fixture_with_criteria(permission, json!([])).await
}

async fn fixture_with_criteria(
    permission: &str,
    acceptance: serde_json::Value,
) -> Result<(tempfile::TempDir, Arc<RunContext>)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    let data = temp.path().join("data");
    std::fs::create_dir_all(&root)?;
    let app = Workbench::open(data, root)?;
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"fixture","thread_id":"fixture","permission_mode":permission,"acceptance":acceptance,"execution_mode":"native","workspace":app.default_workspace,"workspace_source":app.default_workspace}),
    )?;
    app.store.put(
        "thread",
        "fixture",
        json!({"id":"fixture","workspace_id":"default"}),
    )?;
    let rid = app.store.create_run(&request, None)?;
    let capabilities = codex_workbench::integrations::snapshot(&app, "default").await?;
    let model = app.model.try_lock().unwrap().clone();
    let ctx = Arc::new(RunContext {
        #[cfg(feature = "app-server")]
        control: Mutex::new(None),
        root: app.default_workspace.clone(),
        model,
        app,
        rid,
        agent_id: None,
        request,
        cancel: tokio_util::sync::CancellationToken::new(),
        run_cancel: tokio_util::sync::CancellationToken::new(),
        started: Instant::now(),
        progress: Arc::new(Mutex::new(Progress::default())),
        observed: Arc::new(Mutex::new(HashMap::new())),
        mutations: Arc::new(Mutex::new(())),
        grants: Arc::new(Mutex::new(HashSet::new())),
        criteria: Arc::new(Mutex::new(Vec::new())),
        budget: Arc::new(std::sync::Mutex::new(Budget::default())),
        limit_reason: Arc::new(Mutex::new(None)),
        used_tokens: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        capabilities,
    });
    Ok((temp, ctx))
}

fn query(path: &str, ctx: &RunContext) -> HashMap<String, String> {
    HashMap::from([
        ("path".into(), path.into()),
        ("run_id".into(), ctx.rid.clone()),
    ])
}
fn scope(ctx: &RunContext) -> Scope {
    Scope {
        project: "default".into(),
        thread: "fixture".into(),
        root: ctx.root.clone(),
    }
}

#[tokio::test]
async fn bare_reference_finds_only_unique_files_in_configured_folders() -> Result<()> {
    let (temp, ctx) = fixture("workspace-write").await?;
    let output = temp.path().join("output");
    std::fs::create_dir(&output)?;
    let output = output.canonicalize()?;
    let name = "三城 复盘.pptx";
    std::fs::write(output.join(name), b"fixture")?;
    let reference = HashMap::from([("path".into(), name.into())]);
    let open = || deliveries::target(&ctx.app, &scope(&ctx), &reference, false);
    assert!(
        open().is_err(),
        "an unregistered sibling is outside the project"
    );

    let mut project = ctx.app.store.entity("project", "default")?.unwrap();
    project["folders"] = json!([
        {"id":"primary","path":ctx.root},
        {"id":"output","path":output}
    ]);
    ctx.app.store.put("project", "default", project.clone())?;
    assert_eq!(open()?["path"], format!("@root/output/{name}"));
    assert!(deliveries::target(&ctx.app, &scope(&ctx), &query(name, &ctx), false).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(output.join(name), output.join("alias.pptx"))?;
        let alias = HashMap::from([("path".into(), "alias.pptx".into())]);
        assert!(deliveries::target(&ctx.app, &scope(&ctx), &alias, false).is_err());
    }

    std::fs::write(ctx.root.join(name), b"different")?;
    assert!(open().unwrap_err().to_string().contains("同名"));
    let explicit = HashMap::from([("path".into(), format!("@root/output/{name}"))]);
    assert_eq!(
        deliveries::target(&ctx.app, &scope(&ctx), &explicit, false)?["size"],
        7
    );

    std::fs::remove_file(ctx.root.join(name))?;
    project["folders"] = json!([{"id":"primary","path":ctx.root}]);
    ctx.app.store.put("project", "default", project)?;
    assert!(open().is_err(), "a removed folder must no longer resolve");
    Ok(())
}

#[tokio::test]
async fn command_outputs_are_discovered_and_deleted_files_are_not_delivered() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    std::fs::write(ctx.root.join("seed.bin"), b"PK\0binary fixture")?;
    std::fs::write(ctx.root.join("before.rs"), "old line\n")?;
    std::fs::write(ctx.root.join("removed.txt"), "remove me\n")?;
    std::fs::write(ctx.root.join("unchanged.txt"), "user work\n")?;
    deliveries::begin(&ctx).await?;
    let output=tools::dispatch(ctx.clone(),"run_command",json!({"command":"cp seed.bin 'AI 行业趋势.pptx' && printf 'new line\\n' > before.rs && rm removed.txt && touch verify.tmp && rm verify.tmp","timeout":10}),"create-output",None).await?;
    assert_eq!(output["ok"], true, "{output}");
    let delivery = deliveries::finish(&ctx).await;
    assert_eq!(delivery["limited"], false, "{delivery}");
    let paths = delivery["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(paths, vec!["AI 行业趋势.pptx", "before.rs"]);
    let changes = delivery["changes"].as_array().unwrap();
    let modified = changes.iter().find(|c| c["path"] == "before.rs").unwrap();
    assert_eq!(modified["additions"], 1);
    assert_eq!(modified["deletions"], 1);
    assert!(modified["diff"].as_str().unwrap().contains("-old line"));
    assert!(
        changes
            .iter()
            .any(|c| c["path"] == "removed.txt" && c["kind"] == "deleted")
    );
    assert!(!changes.iter().any(|c| c["path"] == "verify.tmp"));
    assert!(
        ctx.app
            .store
            .entity("delivery_baseline", &ctx.rid)?
            .is_none()
    );
    ctx.app.store.finalize(
        &ctx.rid,
        "completed",
        "`AI 行业趋势.pptx`",
        json!({"delivery":delivery,"thread_id":"fixture"}),
    )?;
    let saved = ctx.app.store.entity("run_delivery", &ctx.rid)?.unwrap();
    assert_eq!(saved, delivery);
    let target = deliveries::target(
        &ctx.app,
        &scope(&ctx),
        &query("AI 行业趋势.pptx", &ctx),
        false,
    )?;
    assert_eq!(target["kind"], "artifact");
    let mut q = query("AI 行业趋势.pptx", &ctx);
    q.insert("version".into(), target["version"].as_str().unwrap().into());
    let downloaded = deliveries::target(&ctx.app, &scope(&ctx), &q, true)?;
    assert!(downloaded["data"].as_str().is_some());
    // A fresh host sees the same persisted delivery and resolves the same file.
    let reopened = Workbench::open(ctx.app.data.clone(), ctx.root.clone())?;
    assert_eq!(
        reopened.store.entity("run_delivery", &ctx.rid)?,
        Some(delivery)
    );
    assert_eq!(
        deliveries::target(
            &reopened,
            &scope(&ctx),
            &query("AI 行业趋势.pptx", &ctx),
            false
        )?["path"],
        "AI 行业趋势.pptx"
    );
    Ok(())
}
#[tokio::test]
async fn delivery_clicks_revalidate_scope_links_file_identity_and_download_version() -> Result<()> {
    let (temp, ctx) = fixture("workspace-write").await?;
    deliveries::begin(&ctx).await?;
    std::fs::write(ctx.root.join("report.txt"), "first")?;
    deliveries::finish(&ctx).await;
    let q = query("report.txt", &ctx);
    let target = deliveries::target(&ctx.app, &scope(&ctx), &q, false)?;
    let absolute = ctx.root.join("report.txt");
    assert_eq!(
        deliveries::target(
            &ctx.app,
            &scope(&ctx),
            &query(absolute.to_str().unwrap(), &ctx),
            false
        )?["path"],
        "report.txt"
    );
    let outside = temp.path().join("outside.txt");
    std::fs::write(&outside, "private")?;
    for raw in [
        outside.to_str().unwrap(),
        "../outside.txt",
        ".env",
        ".git/config",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "https://example.com",
    ] {
        assert!(
            deliveries::target(&ctx.app, &scope(&ctx), &query(raw, &ctx), false).is_err(),
            "accepted {raw}"
        );
    }
    let mut foreign = scope(&ctx);
    let saved_delivery = ctx.app.store.entity("run_delivery", &ctx.rid)?.unwrap();
    ctx.app.store.put(
        "run_delivery",
        &ctx.rid,
        json!({"version":1,"files":[],"changes":[],"limited":true}),
    )?;
    assert!(
        deliveries::target(&ctx.app, &scope(&ctx), &q, false).is_err(),
        "an unavailable original directory identity must not authorize a click"
    );
    ctx.app
        .store
        .put("run_delivery", &ctx.rid, saved_delivery)?;
    foreign.thread = "other".into();
    assert!(deliveries::target(&ctx.app, &foreign, &q, false).is_err());
    let mut versioned = q.clone();
    versioned.insert("version".into(), target["version"].as_str().unwrap().into());
    std::fs::write(&absolute, "second")?;
    assert!(deliveries::target(&ctx.app, &scope(&ctx), &versioned, true).is_err());
    std::fs::remove_file(&absolute)?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, &absolute)?;
        assert!(deliveries::target(&ctx.app, &scope(&ctx), &q, false).is_err());
        std::fs::remove_file(&absolute)?;
    }
    assert!(deliveries::target(&ctx.app, &scope(&ctx), &q, false).is_err());
    std::fs::write(&absolute, "again")?;
    let original = ctx.root.with_extension("old");
    std::fs::rename(&ctx.root, &original)?;
    std::fs::create_dir(&ctx.root)?;
    std::fs::write(ctx.root.join("report.txt"), "wrong directory")?;
    assert!(deliveries::target(&ctx.app, &scope(&ctx), &q, false).is_err());
    Ok(())
}
#[tokio::test]
async fn secondary_roots_and_non_git_files_keep_their_scope_and_saved_diff() -> Result<()> {
    let (temp, ctx) = fixture("workspace-write").await?;
    let extra = temp.path().join("extra");
    std::fs::create_dir(&extra)?;
    let extra = extra.canonicalize()?;
    let mut project = ctx.app.store.entity("project", "default")?.unwrap();
    project["folders"] = json!([{"id":"primary","path":ctx.root},{"id":"extra","path":extra}]);
    project["primary_folder_id"] = json!("primary");
    ctx.app.store.put("project", "default", project)?;
    std::fs::write(extra.join("source.py"), "before\n")?;
    deliveries::begin(&ctx).await?;
    std::fs::write(extra.join("source.py"), "after\n")?;
    std::fs::write(extra.join("中文 空格.txt"), "new\n")?;
    std::fs::create_dir(ctx.root.join("node_modules"))?;
    std::fs::write(ctx.root.join("node_modules/ignored.txt"), "ignore")?;
    std::fs::write(ctx.root.join(".env"), "secret")?;
    let d = deliveries::finish(&ctx).await;
    assert_eq!(d["files"].as_array().unwrap().len(), 2, "{d}");
    assert!(
        d["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["path"].as_str().unwrap().starts_with("@root/extra/"))
    );
    assert_eq!(
        deliveries::target(
            &ctx.app,
            &scope(&ctx),
            &query("@root/extra/中文 空格.txt", &ctx),
            false
        )?["kind"],
        "text"
    );
    let mut project = ctx.app.store.entity("project", "default")?.unwrap();
    project["folders"] = json!([{"id":"primary","path":ctx.root}]);
    ctx.app.store.put("project", "default", project)?;
    assert!(
        deliveries::target(
            &ctx.app,
            &scope(&ctx),
            &query("@root/extra/中文 空格.txt", &ctx),
            false
        )
        .is_err()
    );
    Ok(())
}
#[tokio::test]
async fn limited_scan_never_invents_old_files_as_new_deliverables() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    deliveries::begin(&ctx).await?;
    let mut baseline = ctx
        .app
        .store
        .entity("delivery_baseline", &ctx.rid)?
        .unwrap();
    baseline["limited"] = json!(true);
    ctx.app.store.put("delivery_baseline", &ctx.rid, baseline)?;
    std::fs::write(ctx.root.join("unobserved.txt"), "cannot prove this is new")?;
    let value = deliveries::finish(&ctx).await;
    assert_eq!(value["limited"], true);
    assert!(value["files"].as_array().unwrap().is_empty());
    Ok(())
}

fn deck(title: &str) -> Result<Vec<u8>> {
    codex_workbench::artifacts::objects::create_presentation(
        &json!([{"title":title,"body":"交付评审"}]),
    )
}

async fn review_route(
    ctx: &RunContext,
    thread: &str,
    retry: Option<&str>,
) -> Result<serde_json::Value> {
    let query = HashMap::from([
        ("thread_id".into(), thread.into()),
        ("run_id".into(), ctx.rid.clone()),
    ]);
    let (method, path, body) = match retry {
        Some(id) => (
            "POST",
            vec!["delivery-checks", "retry"],
            json!({"thread_id":thread,"run_id":ctx.rid,"check_id":id}),
        ),
        None => ("GET", vec!["delivery-checks"], serde_json::Value::Null),
    };
    codex_workbench::workspace::handle(ctx.app.clone(), method, "default", &path, &query, body)
        .await
}

fn receipt_row<'a>(rows: &'a serde_json::Value, field: &str, value: &str) -> &'a serde_json::Value {
    rows.as_array()
        .unwrap()
        .iter()
        .find(|row| row[field] == value)
        .unwrap()
}

#[tokio::test]
async fn historic_output_survives_failed_input_and_isolated_office_retry() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    let input = ctx.root.join("模板.pptx");
    let output = ctx.root.join("交付.pptx");
    std::fs::write(&input, deck("原模板")?)?;
    deliveries::begin(&ctx).await?;
    let bytes = deck("已核验的交付")?;
    std::fs::write(&output, &bytes)?;
    for (id, path, needle, ok) in [
        ("output", "交付.pptx", "已核验的交付", true),
        ("input", "模板.pptx", "修正后的模板", false),
    ] {
        let value = tools::dispatch(
            ctx.clone(),
            "artifact_open",
            json!({"path":path,"delivery_check":{"contains":[needle]}}),
            id,
            None,
        )
        .await?;
        assert_eq!(value["ok"], ok, "{value}");
    }
    // The archive also has an explicit shell check. A client must never be
    // able to submit the shell check ID to the typed retry endpoint.
    ctx.app.store.call_start(&ctx.rid,"shell","run_command",&json!({
        "command":"printf should-never-run > unintended", "delivery_check":{"paths":["模板.pptx"],"expected_last_line":"ok"}
    }),None)?;
    ctx.app.store.call_finish(
        &ctx.rid,
        "shell",
        &json!({"ok":false,"check_status":"failed","outcome_unknown":true}),
    )?;
    let original_delivery = deliveries::finish(&ctx).await;
    ctx.app.store.finalize(
        &ctx.rid,
        "needs_attention",
        "需要处理",
        json!({"delivery":original_delivery}),
    )?;
    let original_run = ctx.app.store.run(&ctx.rid)?;
    let original_calls = ctx.app.store.calls(&ctx.rid)?;
    let receipt = review_route(&ctx, "fixture", None).await?;
    let delivered = receipt_row(&receipt["files"], "path", "交付.pptx");
    assert_eq!(delivered["role"], "output");
    assert_eq!(delivered["status"], "verified", "{receipt}");
    let digest = codex_workbench::types::sha(&bytes);
    assert_eq!(delivered["verified_sha256"], digest);
    let source = receipt_row(&receipt["files"], "path", "模板.pptx");
    assert_eq!(source["role"], "input");
    assert_eq!(source["status"], "failed");
    let failed = receipt_row(&receipt["checks"], "id", "input");
    assert_eq!(failed["retryable"], true);
    assert!(failed["reason"].as_str().unwrap().contains("修正后的模板"));
    let shell = receipt_row(&receipt["checks"], "tool", "run_command");
    assert_eq!(shell["status"], "unknown");
    assert_eq!(shell["retryable"], false);
    assert!(
        review_route(&ctx, "fixture", shell["id"].as_str())
            .await
            .is_err()
    );
    assert!(!ctx.root.join("unintended").exists());
    let again = review_route(&ctx, "fixture", Some("input")).await?;
    let repeated = receipt_row(&again["checks"], "id", "input");
    assert_eq!(repeated["status"], "failed");
    assert_eq!(repeated["rechecked"], true);
    ctx.app.store.put(
        "thread",
        "other",
        json!({"id":"other","workspace_id":"default"}),
    )?;
    assert!(review_route(&ctx, "other", None).await.is_err());
    assert!(review_route(&ctx, "other", Some("input")).await.is_err());
    assert!(
        review_route(&ctx, "fixture", Some("unknown-id"))
            .await
            .is_err()
    );
    ctx.app
        .store
        .put("thread_history", "other", json!({"prefix_runs":[ctx.rid]}))?;
    let inherited = review_route(&ctx, "other", None).await?;
    assert_eq!(
        receipt_row(&inherited["checks"], "id", "input")["retryable"],
        false
    );
    assert!(review_route(&ctx, "other", Some("input")).await.is_err());
    std::fs::write(&input, deck("修正后的模板")?)?;
    let recovered = review_route(&ctx, "fixture", Some("input")).await?;
    let repaired = receipt_row(&recovered["checks"], "id", "input");
    assert_eq!(repaired["status"], "passed", "{recovered}");
    assert_eq!(repaired["rechecked"], true);
    // The other uncertain check on that input remains unresolved.
    assert_eq!(
        receipt_row(&recovered["files"], "path", "模板.pptx")["status"],
        "unverified"
    );
    assert_eq!(review_route(&ctx, "fixture", None).await?, recovered);
    assert_eq!(ctx.app.store.run(&ctx.rid)?, original_run);
    assert_eq!(ctx.app.store.calls(&ctx.rid)?, original_calls);
    assert_eq!(
        ctx.app.store.entity("run_delivery", &ctx.rid)?,
        Some(original_delivery)
    );

    let mut q = query("交付.pptx", &ctx);
    q.insert("verified_sha256".into(), digest);
    assert!(deliveries::target(&ctx.app, &scope(&ctx), &q, false).is_ok());
    assert!(deliveries::target(&ctx.app, &scope(&ctx), &q, true).is_ok());
    std::fs::write(&output, deck("内容已改变")?)?;
    assert!(deliveries::target(&ctx.app, &scope(&ctx), &q, false).is_err());
    assert!(deliveries::target(&ctx.app, &scope(&ctx), &q, true).is_err());
    Ok(())
}

#[tokio::test]
async fn each_assertion_must_cover_current_bytes_and_have_a_readable_retry_target() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    deliveries::begin(&ctx).await?;
    let path = ctx.root.join("report.pptx");
    for (title, id) in [("初稿", "earlier"), ("终稿", "later")] {
        std::fs::write(&path, deck(title)?)?;
        let value = tools::dispatch(
            ctx.clone(),
            "artifact_open",
            json!({
                "path":"report.pptx","delivery_check":{"contains":[title]}
            }),
            id,
            None,
        )
        .await?;
        assert_eq!(value["ok"], true, "{value}");
    }
    let d = deliveries::finish(&ctx).await;
    ctx.app
        .store
        .finalize(&ctx.rid, "completed", "done", json!({"delivery":d}))?;
    let detail = review_route(&ctx, "fixture", None).await?;
    assert_eq!(detail["files"][0]["status"], "changed", "{detail}");
    let stale = receipt_row(&detail["checks"], "id", "earlier");
    assert_eq!(stale["status"], "unknown");
    assert_eq!(stale["retryable"], true);
    assert_eq!(
        receipt_row(&detail["checks"], "id", "later")["status"],
        "passed"
    );
    std::fs::write(&path, deck("初稿及终稿")?)?;
    review_route(&ctx, "fixture", Some("earlier")).await?;
    let both = review_route(&ctx, "fixture", Some("later")).await?;
    assert_eq!(both["files"][0]["status"], "verified", "{both}");
    assert!(
        both["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["status"] == "passed")
    );
    std::fs::File::create(&path)?.set_len(codex_workbench::artifacts::FILE_LIMIT as u64 + 1)?;
    let too_large = review_route(&ctx, "fixture", None).await?;
    assert_eq!(
        receipt_row(&too_large["checks"], "id", "earlier")["retryable"],
        false
    );
    assert!(
        review_route(&ctx, "fixture", Some("earlier"))
            .await
            .is_err()
    );
    std::fs::remove_file(&path)?;
    let missing = review_route(&ctx, "fixture", None).await?;
    assert_eq!(missing["files"][0]["status"], "unavailable");
    assert_eq!(
        receipt_row(&missing["checks"], "id", "later")["retryable"],
        false
    );
    assert!(review_route(&ctx, "fixture", Some("later")).await.is_err());
    Ok(())
}

#[tokio::test]
async fn foreground_command_receipt_tracks_each_file_and_cannot_be_replayed() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    deliveries::begin(&ctx).await?;
    std::fs::write(ctx.root.join("one.txt"), "one\n")?;
    std::fs::write(ctx.root.join("two.txt"), "two\n")?;
    let value = tools::dispatch(
        ctx.clone(),
        "run_command",
        json!({"command":"cat one.txt two.txt","delivery_check":{
            "paths":["./one.txt","two.txt"],"expected_stdout":"one\ntwo"
        }}),
        "two-files",
        None,
    )
    .await?;
    assert_eq!(value["ok"], true, "{value}");
    let d = deliveries::finish(&ctx).await;
    ctx.app
        .store
        .finalize(&ctx.rid, "completed", "done", json!({"delivery":d}))?;
    let detail = review_route(&ctx, "fixture", None).await?;
    assert_eq!(detail["checks"].as_array().unwrap().len(), 2);
    assert_ne!(detail["checks"][0]["id"], detail["checks"][1]["id"]);
    for check in detail["checks"].as_array().unwrap() {
        assert_eq!(check["status"], "passed", "{detail}");
        assert_eq!(check["retryable"], false);
        assert!(
            review_route(&ctx, "fixture", check["id"].as_str())
                .await
                .is_err()
        );
    }
    std::fs::write(ctx.root.join("one.txt"), "changed\n")?;
    let detail = review_route(&ctx, "fixture", None).await?;
    assert_eq!(
        receipt_row(&detail["files"], "path", "one.txt")["status"],
        "changed"
    );
    assert_eq!(
        receipt_row(&detail["files"], "path", "two.txt")["status"],
        "verified"
    );
    Ok(())
}

#[tokio::test]
async fn exact_content_contract_without_tool_calls_exposes_the_saved_byte_version() -> Result<()> {
    let (_temp, ctx) = fixture_with_criteria(
        "workspace-write",
        json!([
            {"kind":"file_equals","path":"one.txt","expected":"one","description":"first file"},
            {"kind":"file_equals","path":"two.txt","expected":"two","description":"second file"}
        ]),
    )
    .await?;
    deliveries::begin(&ctx).await?;
    std::fs::write(ctx.root.join("one.txt"), "one")?;
    std::fs::write(ctx.root.join("two.txt"), "two")?;
    let d = deliveries::finish(&ctx).await;
    assert_eq!(d["verification"]["source"], "file_equals", "{d}");
    ctx.app
        .store
        .finalize(&ctx.rid, "completed", "done", json!({"delivery":d}))?;
    std::fs::write(ctx.root.join("one.txt"), "changed")?;
    let detail = review_route(&ctx, "fixture", None).await?;
    let exact: Vec<_> = detail["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["tool"] == "file_equals")
        .collect();
    assert_eq!(exact.len(), 2);
    assert_eq!(
        exact.iter().find(|c| c["path"] == "one.txt").unwrap()["status"],
        "unknown"
    );
    assert_eq!(
        exact.iter().find(|c| c["path"] == "two.txt").unwrap()["status"],
        "passed"
    );
    Ok(())
}

#[tokio::test]
async fn verified_document_keeps_the_required_command_failure_with_its_actual_diagnostic()
-> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    deliveries::begin(&ctx).await?;
    let error_line = "AttributeError: 'int' object has no attribute 'replace'";
    let cmd = "printf '%s\n' 'Traceback' \"AttributeError: 'int' object has no attribute 'replace'\" >&2; exit 1";
    let failed = tools::dispatch(
        ctx.clone(),
        "run_command",
        json!({"command":cmd}),
        "generator",
        None,
    )
    .await?;
    assert_eq!(failed["ok"], false, "{failed}");
    assert!(failed["error"].is_null());
    assert!(
        failed["result"]["commands"][0]["stderr"]
            .as_str()
            .unwrap()
            .contains(error_line)
    );
    std::fs::write(ctx.root.join("交付.pptx"), deck("订单")?)?;
    let value = tools::dispatch(
        ctx.clone(),
        "artifact_open",
        json!({"path":"交付.pptx","delivery_check":{"contains":["订单"]}}),
        "verified",
        None,
    )
    .await?;
    assert_eq!(value["ok"], true);
    let delivery = deliveries::finish(&ctx).await;
    ctx.app.store.finalize(
        &ctx.rid,
        "needs_attention",
        "文件已验证，另有一项操作失败",
        json!({"delivery":delivery}),
    )?;
    let original = ctx.app.store.run(&ctx.rid)?;
    let review = review_route(&ctx, "fixture", None).await?;
    assert_eq!(review["files"][0]["status"], "verified", "{review}");
    assert_eq!(review["blockers"].as_array().unwrap().len(), 1, "{review}");
    let blocker = &review["blockers"][0];
    assert_eq!(blocker["tool"], "run_command");
    assert_eq!(blocker["id"], "generator");
    assert!(
        blocker["reason"].as_str().unwrap().contains(error_line),
        "{blocker}"
    );
    assert!(blocker["reason"].as_str().unwrap().contains("退出码 1"));
    assert!(!blocker.to_string().contains("printf"));
    assert!(blocker["path"].is_null());
    assert!(
        review_route(&ctx, "fixture", Some("generator"))
            .await
            .is_err()
    );
    assert_eq!(ctx.app.store.run(&ctx.rid)?, original);
    Ok(())
}

#[tokio::test]
async fn task_blockers_deduplicate_checks_and_unknown_results_and_respect_supersession()
-> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    std::fs::write(ctx.root.join("input.pptx"), deck("原模板")?)?;
    deliveries::begin(&ctx).await?;
    tools::dispatch(
        ctx.clone(),
        "artifact_open",
        json!({"path":"input.pptx","delivery_check":{"contains":["不存在"]}}),
        "file-check",
        None,
    )
    .await?;
    let delivery = deliveries::finish(&ctx).await;
    let mut saved = delivery;
    saved["verification"] =
        json!({"covers_changes":true,"superseded_failures":["run_command:old"]});
    ctx.app.store.put("run_delivery", &ctx.rid, saved.clone())?;
    for (id, cmd, unknown) in [
        ("old", "old", false),
        ("probe", "probe", false),
        ("effects", "upload", true),
        ("recovered", "past", false),
    ] {
        ctx.app.store.call_start(
            &ctx.rid,
            id,
            "run_command",
            &json!({"command":cmd,"probe":id=="probe"}),
            None,
        )?;
        ctx.app.store.call_finish(
            &ctx.rid,
            id,
            &json!({"ok":false,"error":"fixture","outcome_unknown":unknown}),
        )?;
    }
    ctx.app.store.snapshot(&ctx.rid,&json!({"progress":{
        "failures":[r#"delivery_check:["input.pptx"]"#,"run_command:old","run_command:probe","run_command:upload","run_tests:missing"],
        "probe_failures":["run_command:probe"],
        "unknown":["run_command:upload","run_command:effects","external_app:missing"]
    }}))?;
    ctx.app.store.finalize(
        &ctx.rid,
        "needs_attention",
        "pending",
        json!({"delivery":saved}),
    )?;
    let review = review_route(&ctx, "fixture", None).await?;
    assert_eq!(review["checks"][0]["status"], "failed");
    let blockers = &review["blockers"];
    assert_eq!(blockers.as_array().unwrap().len(), 3, "{review}");
    assert!(
        receipt_row(blockers, "id", "effects")["reason"]
            .as_str()
            .unwrap()
            .contains("结果未知")
    );
    for id in ["unmatched-unknown", "unmatched-failures"] {
        assert!(
            receipt_row(blockers, "id", id)["reason"]
                .as_str()
                .unwrap()
                .contains("1 条")
        );
    }
    saved["verification"]["covers_changes"] = json!(false);
    ctx.app.store.put("run_delivery", &ctx.rid, saved)?;
    let uncovered = review_route(&ctx, "fixture", None).await?;
    assert_eq!(uncovered["blockers"].as_array().unwrap().len(), 4);
    assert_eq!(
        receipt_row(&uncovered["blockers"], "id", "old")["tool"],
        "run_command"
    );
    Ok(())
}
