#![allow(clippy::unwrap_used)] // Failed fixture invariants should fail the test.
use anyhow::Result;
use codex_workbench::{
    Workbench,
    policy::Progress,
    ptc,
    runtime::{Budget, RunContext},
    tools,
    types::RunRequest,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Instant,
};
use tokio::sync::Mutex;

async fn fixture(permission: &str) -> Result<(tempfile::TempDir, Arc<RunContext>)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    let data = temp.path().join("data");
    std::fs::create_dir_all(&root)?;
    let app = Workbench::open(data, root)?;
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"fixture","thread_id":"fixture","permission_mode":permission,"execution_mode":"native"}),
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

#[tokio::test]
async fn git_review_tools_read_authorized_secondary_sources_and_reject_foreign_or_revoked_scopes()
-> Result<()> {
    let (temp, ctx) = fixture("read-only").await?;
    ctx.app.store.put("thread","fixture",json!({"id":"fixture","workspace_id":"default","isolation":"shared","role":null,"archived":false}))?;
    let secondary = temp.path().join("secondary");
    std::fs::create_dir(&secondary)?;
    let secondary = secondary.canonicalize()?;
    let foreign = temp.path().join("foreign");
    std::fs::create_dir(&foreign)?;
    let foreign = foreign.canonicalize()?;
    for (root, content) in [
        (&ctx.root, "primary working\n"),
        (&secondary, "secondary working\n"),
        (&foreign, "FOREIGN_PRIVATE_CONTENT\n"),
    ] {
        for args in [
            &["init"][..],
            &["config", "user.name", "Fixture"],
            &["config", "user.email", "fixture@example.invalid"],
        ] {
            codex_workbench::worktrees::git(root, args, None).await?;
        }
        std::fs::write(root.join("file.txt"), "base\n")?;
        codex_workbench::worktrees::git(root, &["add", "."], None).await?;
        codex_workbench::worktrees::git(root, &["commit", "-m", "base"], None).await?;
        codex_workbench::worktrees::git(root, &["branch", "baseline"], None).await?;
        std::fs::write(root.join("file.txt"), content)?;
    }
    let mut project = ctx.app.store.entity("project", "default")?.unwrap();
    project["folders"] =
        json!([{"id":"primary","path":ctx.root},{"id":"secondary","path":secondary}]);
    ctx.app.store.put("project", "default", project.clone())?;
    let source=codex_workbench::workspace::handle(ctx.app.clone(),"POST","default",&["git","sources"],&HashMap::new(),json!({"thread_id":"fixture","repository_root":secondary,"root":secondary,"kind":"branch","base_ref":"baseline","head_ref":"HEAD","working_tree":true})).await?;
    let id = source["id"].as_str().unwrap();
    let native = tools::dispatch(
        ctx.clone(),
        "read_git_review",
        json!({"source_id":id,"path":"file.txt"}),
        "secondary-native",
        None,
    )
    .await?;
    assert_eq!(native["ok"], true, "{native}");
    assert_eq!(native["result"]["root"], json!(secondary));
    assert!(
        native["result"]["diff"]
            .as_str()
            .unwrap()
            .contains("+secondary working")
    );
    let ptc = ptc::run(
        ctx.clone(),
        &format!(
            "result = call_tool('read_git_review', {{'source_id': '{id}', 'path': 'file.txt'}})"
        ),
        "secondary-ptc",
    )
    .await?;
    assert_eq!(ptc["ok"], true, "{ptc}");
    assert!(ptc.to_string().contains("+secondary working"));
    let primary=codex_workbench::workspace::handle(ctx.app.clone(),"POST","default",&["git","sources"],&HashMap::new(),json!({"thread_id":"fixture","root":ctx.root,"kind":"branch","base_ref":"baseline","head_ref":"HEAD","working_tree":true})).await?;
    let result = tools::dispatch(
        ctx.clone(),
        "read_git_review",
        json!({"source_id":primary["id"],"path":"file.txt"}),
        "primary-still-primary",
        None,
    )
    .await?;
    assert_eq!(result["ok"], true);
    assert_eq!(result["result"]["root"], json!(ctx.root));
    assert!(result.to_string().contains("+primary working"));
    for (id, key, value) in [
        ("foreign-project", "project", json!("other")),
        ("foreign-thread", "thread_id", json!("other")),
        ("foreign-root", "root", json!(foreign)),
    ] {
        let mut forged = source.clone();
        forged["id"] = json!(id);
        forged[key] = value;
        ctx.app.store.put("git_review_source", id, forged)?;
        let result = tools::dispatch(
            ctx.clone(),
            "read_git_review",
            json!({"source_id":id,"path":"file.txt"}),
            id,
            None,
        )
        .await?;
        assert_eq!(result["ok"], false, "{result}");
        assert!(!result.to_string().contains("FOREIGN_PRIVATE_CONTENT"));
    }
    let agent = ctx.for_agent("child".into(), ctx.cancel.child_token());
    assert!(
        tools::dispatch(
            agent,
            "read_git_review",
            json!({"source_id":id,"path":"file.txt"}),
            "child-denied",
            None
        )
        .await
        .is_err()
    );
    project["folders"] = json!([{"id":"primary","path":ctx.root}]);
    ctx.app.store.put("project", "default", project)?;
    let revoked = tools::dispatch(
        ctx.clone(),
        "read_git_review",
        json!({"source_id":id,"path":"file.txt"}),
        "secondary-revoked",
        None,
    )
    .await?;
    assert_eq!(revoked["ok"], false, "{revoked}");
    Ok(())
}

#[tokio::test]
async fn official_skills_keep_native_ptc_evidence_and_reject_stale_authorization() -> Result<()> {
    for ptc_mode in [false, true] {
        let (_temp, mut ctx) = fixture("read-only").await?;
        // Production creates the main chat before RunContext; direct tool fixtures
        // must provide that same scope identity for skill revalidation.
        ctx.app.store.put("thread","fixture",json!({"id":"fixture","workspace_id":"default","isolation":"shared","role":null,"archived":false}))?;
        let directory = ctx.root.join(".agents/skills/audit");
        std::fs::create_dir_all(&directory)?;
        let content =
            "---\r\nname: audit\r\ndescription: Build for AWS: ECS\r\n---\r\nfixture skill body";
        std::fs::write(directory.join("SKILL.md"), content)?;
        let captured = codex_workbench::integrations::snapshot(&ctx.app, "default").await?;
        let context = Arc::get_mut(&mut ctx).unwrap();
        context.capabilities = captured;
        context.request.execution_mode = if ptc_mode {
            codex_workbench::types::ExecutionMode::Ptc
        } else {
            codex_workbench::types::ExecutionMode::Native
        };
        let invoke = |call: &'static str| {
            let ctx = ctx.clone();
            async move {
                if ptc_mode {
                    tools::dispatch(
                        ctx,
                        "run_code",
                        json!({"code":"result = call_tool('skill', {'name':'local:audit'})"}),
                        call,
                        None,
                    )
                    .await
                } else {
                    tools::dispatch(ctx, "skill", json!({"name":"local:audit"}), call, None).await
                }
            }
        };
        assert!(
            invoke("loaded")
                .await?
                .to_string()
                .contains("fixture skill body")
        );
        assert!(
            ctx.app
                .store
                .calls(&ctx.rid)?
                .iter()
                .any(|c| c["name"] == "skill" && c.to_string().contains("fixture skill body"))
        );
        assert!(
            !ctx.app
                .store
                .events(&ctx.rid, -1)?
                .iter()
                .any(|e| e["kind"] == "approval_request")
        );
        let calls = ctx.app.store.calls(&ctx.rid)?.len();
        assert!(calls >= 1);
        ctx.app
            .store
            .put("skill_state", "default:local:audit", json!(false))?;
        let denied = invoke("revoked").await?;
        assert!(denied.to_string().contains("授权已变化"), "{denied}");
        ctx.app.store.delete("skill_state", "default:local:audit")?;
        std::fs::write(
            directory.join("SKILL.md"),
            content.replace("body", "changed"),
        )?;
        assert!(invoke("changed").await?.to_string().contains("授权已变化"));
        assert!(ctx.app.store.calls(&ctx.rid)?.len() > calls);
    }
    Ok(())
}
#[tokio::test]
async fn ptc_short_circuits_and_retains_python_shapes() -> Result<()> {
    let (_temp, ctx) = fixture("read-only").await?;
    let result=ptc::run(ctx,"a = False and call_tool('read_file', {'path': 'missing'})\nb = True or call_tool('read_file', {'path': 'missing'})\nresult = {'a': a, 'b': b, 'sum': sum([1, 2, 3]), 'tail': 'abcd'[1:3]}","outer").await?;
    assert_eq!(result, json!({"a":false,"b":true,"sum":6,"tail":"bc"}));
    Ok(())
}

#[tokio::test]
async fn ptc_rejected_file_loop_recovers_with_explicit_parallel_reads() -> Result<()> {
    let (_temp, mut ctx) = fixture("read-only").await?;
    Arc::get_mut(&mut ctx).unwrap().request.execution_mode =
        codex_workbench::types::ExecutionMode::Ptc;
    std::fs::write(ctx.root.join("a.md"), "甲\n")?;
    std::fs::write(ctx.root.join("b.md"), "乙\n")?;

    let failed = tools::dispatch(
        ctx.clone(),
        "run_code",
        json!({"code": "first = call_tool('read_file', {'path':'a.md'})\nfiles = ['a.md', 'b.md']\nresult = {}\nfor f in files:\n    result[f] = call_tool('read_file', {'path': f})"}),
        "invalid-file-loop",
        None,
    )
    .await?;
    assert_eq!(failed["ok"], false, "{failed}");
    assert_eq!(failed["outcome_unknown"], false, "{failed}");
    let error = failed["error"].as_str().unwrap();
    assert!(
        error.contains("for/while") && error.contains("尚未执行"),
        "{error}"
    );
    assert!(
        ctx.app
            .store
            .calls(&ctx.rid)?
            .iter()
            .all(|call| call["name"] == "run_code"),
        "validation must happen before the first file read"
    );

    let example = error
        .split_once("例如 ")
        .and_then(|(_, rest)| rest.split_once('。'))
        .map(|(code, _)| code)
        .unwrap();
    let schemas = tools::schemas(&ctx).await?;
    assert!(
        schemas[0]["description"]
            .as_str()
            .unwrap()
            .contains(example)
    );
    let recovered = tools::dispatch(
        ctx,
        "run_code",
        json!({"code": example}),
        "parallel-file-read",
        None,
    )
    .await?;
    assert_eq!(recovered["ok"], true, "{recovered}");
    assert_eq!(recovered["result"][0]["result"]["content"], "甲\n");
    assert_eq!(recovered["result"][1]["result"]["content"], "乙\n");
    Ok(())
}

#[tokio::test]
async fn ptc_schema_and_runtime_agree_on_unicode_code_length() -> Result<()> {
    let (_temp, mut ctx) = fixture("read-only").await?;
    Arc::get_mut(&mut ctx).unwrap().request.execution_mode =
        codex_workbench::types::ExecutionMode::Ptc;
    let schemas = tools::schemas(&ctx).await?;
    let schema = schemas.iter().find(|s| s["name"] == "run_code").unwrap();
    assert_eq!(
        schema["parameters"]["properties"]["code"]["maxLength"],
        8000
    );
    let description = schema["description"].as_str().unwrap();
    for constraint in [
        "8000",
        "Unicode",
        "40 条",
        "240",
        "12 次",
        "40000",
        "4000000",
        "两个位置参数",
        "open",
        "嵌套 run_code",
    ] {
        assert!(
            description.contains(constraint),
            "missing {constraint}: {description}"
        );
    }
    let validator = jsonschema::validator_for(&schema["parameters"])?;
    let prefix = "result = '好'\n#";
    let code = format!("{prefix}{}", "玉".repeat(8000 - prefix.chars().count()));
    assert!(
        code.len() > 8000,
        "the limit counts characters, not UTF-8 bytes"
    );
    assert!(validator.is_valid(&json!({"code":code})));
    assert_eq!(
        ptc::run(ctx.clone(), &code, "exact-limit").await?,
        json!("好")
    );
    let too_long = format!("{code}玉");
    assert!(!validator.is_valid(&json!({"code":too_long})));
    for error in [
        ptc::run(ctx.clone(), &too_long, "over-limit")
            .await
            .unwrap_err(),
        tools::dispatch(
            ctx.clone(),
            "run_code",
            json!({"code":too_long}),
            "schema-over-limit",
            None,
        )
        .await
        .unwrap_err(),
    ] {
        let message = error.to_string();
        assert!(
            message.contains("8000") && message.contains("8001") && message.contains("Unicode"),
            "{message}"
        );
        assert!(message.contains("多次受控编辑"), "{message}");
        assert!(
            message.len() < 1000,
            "do not echo the entire overlong document"
        );
    }
    assert!(ctx.app.store.calls(&ctx.rid)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn ptc_invalid_calls_report_the_cause_and_recover_with_correct_format() -> Result<()> {
    let (_temp, mut ctx) = fixture("workspace-write").await?;
    Arc::get_mut(&mut ctx).unwrap().request.execution_mode =
        codex_workbench::types::ExecutionMode::Ptc;
    let invalid = [
        (
            "result = call_tool('apply_patch', {'path':'audit.md','old_text':'','new_text':open('/dev/null').read()})",
            ".read(...)",
            "call_tool('apply_patch'",
        ),
        (
            "result = open('audit.md')",
            "不支持函数 open",
            "call_tool('run_command', {'command':'python3 analysis.py'})",
        ),
        (
            "result = call_tool('read_file', path='audit.md')",
            "不接受关键字参数",
            "第二个位置参数",
        ),
        (
            "result = call_tool('apply_patch', 'audit.md', '', '# test')",
            "实际收到 4 个",
            "不能把 path、old_text、new_text 拆成",
        ),
        (
            "result = call_tool('read_file')",
            "实际收到 1 个",
            "恰好两个位置参数",
        ),
        (
            "result = tool_call()",
            "实际收到 0 个",
            "tool_call('工具名'",
        ),
        (
            "result = call_tool(42, {})",
            "第一个参数必须是工具名称字符串",
            "call_tool('read_file'",
        ),
        (
            "result = call_tool('read_file', 'audit.md')",
            "第二个参数必须是参数对象",
            "无参数工具也必须传 {}",
        ),
    ];
    for (index, (code, cause, correction)) in invalid.into_iter().enumerate() {
        let value = tools::dispatch(
            ctx.clone(),
            "run_code",
            json!({"code":code}),
            &format!("invalid-{index}"),
            None,
        )
        .await?;
        assert_eq!(value["ok"], false, "{value}");
        assert_eq!(value["outcome_unknown"], false, "{value}");
        let error = value["error"].as_str().unwrap();
        assert!(
            error.contains(cause) && error.contains(correction),
            "{error}"
        );
        assert!(!ctx.root.join("audit.md").exists());
    }
    assert!(
        ctx.app
            .store
            .calls(&ctx.rid)?
            .iter()
            .all(|call| call["name"] == "run_code")
    );
    ctx.grants.lock().await.insert("apply_patch".into());
    let value = tools::dispatch(ctx.clone(), "run_code", json!({"code":"result = call_tool('apply_patch', {'path':'audit.md','old_text':'','new_text':'# test'})"}), "corrected-write", None).await?;
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(
        std::fs::read_to_string(ctx.root.join("audit.md"))?,
        "# test"
    );
    Ok(())
}

#[tokio::test]
async fn ptc_invalid_arity_is_rejected_before_any_tool_effects() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    ctx.grants.lock().await.insert("apply_patch".into());
    let code = "first = call_tool('apply_patch', {'path':'should-not-exist','old_text':'','new_text':'bad'})\nresult = call_tool('read_file', 'a', 'b')";
    let error = ptc::run(ctx.clone(), code, "invalid-program")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("实际收到 3 个"));
    let missing_result = "r = call_tool('apply_patch', {'path':'should-not-exist','old_text':'','new_text':'bad'})\nr";
    assert!(
        ptc::run(ctx.clone(), missing_result, "missing-result")
            .await
            .unwrap_err()
            .to_string()
            .contains("必须设置 result")
    );
    assert!(!ctx.root.join("should-not-exist").exists());
    assert!(ctx.app.store.calls(&ctx.rid)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn ptc_declared_statement_node_and_call_limits_match_execution() -> Result<()> {
    let (_temp, ctx) = fixture("read-only").await?;
    let forty = format!("{}result = 1", "x = 0\n".repeat(39));
    assert_eq!(ptc::run(ctx.clone(), &forty, "forty").await?, json!(1));
    let error = ptc::run(ctx.clone(), &format!("x = 0\n{forty}"), "forty-one")
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("40") && error.contains("41") && error.contains("拆分"),
        "{error}"
    );
    let nodes = |count| format!("result = [{}]", vec!["0"; count].join(","));
    assert_eq!(
        ptc::run(ctx.clone(), &nodes(238), "240-nodes")
            .await?
            .as_array()
            .unwrap()
            .len(),
        238
    );
    let error = ptc::run(ctx.clone(), &nodes(239), "241-nodes")
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("240") && error.contains("简化"), "{error}");
    std::fs::write(ctx.root.join("sample.txt"), "fixture")?;
    let reads = "r = call_tool('read_file', {'path':'sample.txt'})\n";
    let twelve = format!("{}result = r", reads.repeat(12));
    assert_eq!(ptc::run(ctx.clone(), &twelve, "twelve").await?["ok"], true);
    let before = ctx.app.store.calls(&ctx.rid)?.len();
    let error = ptc::run(ctx.clone(), &format!("{reads}{twelve}"), "thirteen")
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("12") && error.contains("串行与并发合计") && error.contains("勿重复执行"),
        "{error}"
    );
    assert_eq!(ctx.app.store.calls(&ctx.rid)?.len() - before, 12);
    let before = ctx.app.store.calls(&ctx.rid)?.len();
    let parallel = format!(
        "{reads}result = parallel([{}])",
        ["tool_call('read_file', {'path':'sample.txt'})"; 12].join(",")
    );
    let error = ptc::run(ctx.clone(), &parallel, "mixed-thirteen")
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("12") && error.contains("串行与并发合计"),
        "{error}"
    );
    assert_eq!(
        ctx.app.store.calls(&ctx.rid)?.len() - before,
        1,
        "over-budget parallel batch must not dispatch any calls"
    );
    Ok(())
}

#[tokio::test]
async fn ptc_preserves_large_tool_evidence_without_allowing_unbounded_generated_results()
-> Result<()> {
    let (_temp, mut ctx) = fixture("read-only").await?;
    Arc::get_mut(&mut ctx).unwrap().request.execution_mode =
        codex_workbench::types::ExecutionMode::Ptc;
    std::fs::write(ctx.root.join("large.txt"), "玉观音".repeat(8000))?;
    let result = tools::dispatch(
        ctx.clone(),
        "run_code",
        json!({"code":"result = call_tool('read_file', {'path':'large.txt'})"}),
        "large-result",
        None,
    )
    .await?;
    assert_eq!(result["ok"], true, "{result}");
    assert!(result.to_string().len() > 40_000);
    let saved = ctx
        .app
        .store
        .calls(&ctx.rid)?
        .into_iter()
        .find(|call| call["call_id"] == "large-result")
        .unwrap();
    assert!(saved.to_string().contains(&"玉观音".repeat(8000)));
    let parallel=ptc::run(ctx.clone(),"result = parallel([tool_call('read_file', {'path':'large.txt'}),tool_call('read_file', {'path':'large.txt'})])","parallel-result").await?;
    assert_eq!(parallel.as_array().unwrap().len(), 2);
    assert!(
        ptc::run(ctx.clone(), "result = '玉'*14000", "generated-result")
            .await
            .is_err()
    );
    assert!(
        ptc::run(
            ctx,
            "x = call_tool('read_file', {'path':'large.txt'})\nresult = [x]*3",
            "duplicated-result"
        )
        .await
        .is_err()
    );
    Ok(())
}
#[tokio::test]
async fn ptc_rejects_mutation_in_parallel_before_effects() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    assert!(ptc::run(ctx.clone(),"result = parallel([tool_call('apply_patch', {'path':'a','old_text':'','new_text':'bad'})])","outer").await.is_err());
    assert!(!ctx.root.join("a").exists());
    Ok(())
}
#[tokio::test]
async fn observed_versions_and_restore_protect_user_edits() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    std::fs::write(ctx.root.join("a.txt"), "first\r\n")?;
    tools::dispatch(
        ctx.clone(),
        "read_file",
        json!({"path":"a.txt"}),
        "read",
        None,
    )
    .await?;
    ctx.grants.lock().await.insert("apply_patch".into());
    ctx.grants.lock().await.insert("edit_restore".into());
    let edit = tools::dispatch(
        ctx.clone(),
        "apply_patch",
        json!({"path":"a.txt","old_text":"first","new_text":"second"}),
        "edit",
        None,
    )
    .await?;
    assert_eq!(edit["ok"], true);
    assert_eq!(std::fs::read(ctx.root.join("a.txt"))?, b"second\r\n");
    std::fs::write(ctx.root.join("a.txt"), "user modification")?;
    let result = tools::dispatch(
        ctx.clone(),
        "edit_restore",
        json!({"edit_id":edit["result"]["edit_id"]}),
        "restore",
        None,
    )
    .await?;
    assert_eq!(result["ok"], false);
    assert_eq!(
        std::fs::read_to_string(ctx.root.join("a.txt"))?,
        "user modification"
    );
    Ok(())
}
#[tokio::test]
async fn read_only_rejects_writes_but_allows_todos() -> Result<()> {
    let (_temp, ctx) = fixture("read-only").await?;
    assert!(
        tools::dispatch(
            ctx.clone(),
            "apply_patch",
            json!({"path":"a","old_text":"","new_text":"x"}),
            "write",
            None
        )
        .await
        .is_err()
    );
    let plan = tools::dispatch(
        ctx,
        "todo_write",
        json!({"items":[{"content":"read","status":"pending"}]}),
        "todo",
        None,
    )
    .await?;
    assert_eq!(plan["ok"], true);
    Ok(())
}
#[tokio::test]
async fn approval_rejection_cannot_grant_an_external_edit() -> Result<()> {
    let (temp, ctx) = fixture("workspace-write").await?;
    let external = temp.path().join("external");
    std::fs::create_dir(&external)?;
    let actor_ctx = ctx.clone();
    let target = external.clone();
    let actor = tokio::spawn(async move {
        tools::dispatch(
            actor_ctx,
            "request_permissions",
            json!({"permissions":{"file_system":{"write":[target]}}}),
            "permission",
            None,
        )
        .await
    });
    let id = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Some(i) = ctx
                .app
                .store
                .entities("interaction")
                .unwrap()
                .into_iter()
                .find(|i| i["status"] == "pending")
            {
                break i["id"].as_str().unwrap().to_owned();
            }
            tokio::task::yield_now().await;
        }
    })
    .await?;
    ctx.app
        .runtime
        .interactions
        .lock()
        .await
        .remove(&id)
        .unwrap()
        .send(json!({"approved":false,"scope":"turn"}))
        .unwrap();
    assert_eq!(actor.await??["result"]["granted"], false);
    let result = tools::dispatch(
        ctx,
        "apply_patch",
        json!({"path":external.join("a"),"old_text":"","new_text":"x"}),
        "write",
        None,
    )
    .await?;
    assert_eq!(result["ok"], false);
    assert!(!external.join("a").exists());
    Ok(())
}

#[tokio::test]
async fn final_result_and_terminal_event_commit_together() -> Result<()> {
    let (_temp, ctx) = fixture("read-only").await?;
    ctx.app.store.finalize(
        &ctx.rid,
        "completed",
        "answer",
        json!({"thread_id":"fixture"}),
    )?;
    assert_eq!(ctx.app.store.run(&ctx.rid)?["status"], "completed");
    assert_eq!(
        ctx.app.store.events(&ctx.rid, -1)?.last().unwrap()["kind"],
        "run_complete"
    );
    assert_eq!(ctx.app.store.messages("fixture")?.len(), 2);
    Ok(())
}
#[test]
fn native_agents_share_tools_but_cannot_use_main_chat_devices() {
    assert!(tools::agent_allowed("run_command"));
    assert!(tools::agent_allowed("apply_patch"));
    assert!(tools::agent_allowed("read_file"));
    assert!(!tools::agent_allowed("browser_snapshot"));
    assert!(!tools::agent_allowed("browser_navigate"));
    assert!(!tools::agent_allowed("read_user_terminal"));
}

#[tokio::test]
async fn legacy_delegation_is_removed_and_agent_edits_reject_other_agents_observations()
-> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    assert!(!tools::catalog(&ctx).await?.iter().any(|tool| {
        tool["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("subagent"))
    }));
    assert!(
        tools::dispatch(
            ctx.clone(),
            "subagent_start",
            json!({"prompt":"old"}),
            "legacy",
            None
        )
        .await
        .is_err()
    );
    let mut legacy = ctx.request.clone();
    legacy.role = Some("research".into());
    assert!(legacy.validate().is_err());
    let file = ctx.root.join("shared.txt");
    std::fs::write(&file, "original")?;
    ctx.grants.lock().await.insert("apply_patch".into());
    let reader = ctx.for_agent("reader".into(), ctx.cancel.child_token());
    let writer = ctx.for_agent("writer".into(), ctx.cancel.child_token());
    for (agent, call) in [
        (reader.clone(), "reader-read"),
        (writer.clone(), "writer-read"),
    ] {
        assert_eq!(
            tools::dispatch(agent, "read_file", json!({"path":"shared.txt"}), call, None).await?["ok"],
            true
        );
    }
    let patch = |text: &str| json!({"path":"shared.txt","old_text":"original","new_text":text});
    assert_eq!(
        tools::dispatch(
            writer,
            "apply_patch",
            patch("writer change"),
            "writer-edit",
            None
        )
        .await?["ok"],
        true
    );
    let stale = tools::dispatch(
        reader,
        "apply_patch",
        patch("reader change"),
        "reader-edit",
        None,
    )
    .await?;
    assert_eq!(stale["ok"], false);
    assert!(stale["error"].as_str().unwrap_or("").contains("修改"));
    assert_eq!(std::fs::read_to_string(file)?, "writer change");
    Ok(())
}

#[test]
fn long_browser_results_preserve_revision_and_form_targets_through_ptc_wrappers() {
    let mut elements = (0..150).map(|index| json!({"target":format!("e{index}"),"tag":"a","label":"导航项目".repeat(30),"type":"","role":null,"disabled":false})).collect::<Vec<_>>();
    elements.push(
        json!({"target":"search","tag":"input","label":"搜索","type":"text","disabled":false}),
    );
    let snapshot = json!({"url":"https://example.test/","title":"long page","revision":"snapshot-revision","tree":"页面内容".repeat(6000),"elements":elements,"truncated":true});
    for output in [
        json!({"ok":true,"result":snapshot}),
        json!({"ok":true,"result":{"ok":true,"result":snapshot}}),
    ] {
        let projected = tools::model_projection("run", "call", &output);
        assert_eq!(projected["offloaded"], true);
        assert!(projected.to_string().len() <= 8000);
        let mut result = &projected["result"];
        while result["revision"].is_null() {
            result = &result["result"];
        }
        assert_eq!(result["revision"], "snapshot-revision");
        assert!(
            result["elements"]
                .as_array()
                .unwrap()
                .iter()
                .any(|element| element["target"] == "search")
        );
        assert_eq!(result["elements_truncated"], true);
    }
}

#[tokio::test]
async fn browser_read_only_and_unknown_outcomes_block_actions_before_service_start() -> Result<()> {
    let (_temp, ctx) = fixture("read-only").await?;
    let catalog = tools::catalog(&ctx).await?;
    assert!(
        catalog
            .iter()
            .any(|tool| tool["name"] == "browser_snapshot")
    );
    assert!(
        !catalog
            .iter()
            .any(|tool| tool["name"] == "browser_navigate")
    );
    assert!(!tools::concurrent("browser_snapshot"));
    assert!(
        tools::dispatch(
            ctx,
            "browser_navigate",
            json!({"url":"http://127.0.0.1:1"}),
            "navigate",
            None
        )
        .await
        .is_err()
    );
    let (_temp, ctx) = fixture("workspace-write").await?;
    ctx.progress
        .lock()
        .await
        .unknown
        .insert("browser_click:prior".into());
    assert!(
        tools::dispatch(
            ctx.clone(),
            "browser_fill",
            json!({"revision":"prior","target":"e1","value":"x"}),
            "fill",
            None
        )
        .await
        .is_err()
    );
    assert!(ctx.app.store.calls(&ctx.rid)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn browser_approval_denial_never_reaches_the_service() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    let actor = tokio::spawn(tools::dispatch(
        ctx.clone(),
        "browser_navigate",
        json!({"url":"http://127.0.0.1:1"}),
        "navigate",
        None,
    ));
    let id = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(id) = ctx
                .app
                .runtime
                .interactions
                .lock()
                .await
                .keys()
                .next()
                .cloned()
            {
                break id;
            }
            tokio::task::yield_now().await;
        }
    })
    .await?;
    ctx.app
        .runtime
        .interactions
        .lock()
        .await
        .remove(&id)
        .unwrap()
        .send(json!({"approved":false}))
        .unwrap();
    let result = actor.await??;
    assert_eq!(result["ok"], false);
    assert!(result["error"].as_str().unwrap().contains("用户拒绝"));
    assert_eq!(result["outcome_unknown"], false);
    Ok(())
}
#[tokio::test]
async fn ptc_cannot_reset_its_limits_by_nesting_the_interpreter() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    assert!(
        ptc::run(
            ctx,
            "result = call_tool('run_code', {'code': 'result = 1'})",
            "outer"
        )
        .await
        .is_err()
    );
    Ok(())
}
#[test]
fn repeated_ptc_errors_without_inner_calls_trigger_stall_detection() {
    let mut progress = Progress::default();
    for _ in 0..5 {
        progress.effect(
            "run_code",
            &json!({"code":"import os"}),
            &json!({"ok":false,"error":"forbidden"}),
        );
        progress.next_round();
    }
    assert_eq!(progress.stalled_rounds, 4);
}
#[test]
fn malformed_or_truncated_provider_results_are_not_successful() {
    assert!(
        codex_workbench::gateway::response_events(
            &json!({"choices":[{"finish_reason":"length","message":{"content":"partial"}}]})
        )
        .is_err()
    );
    assert!(codex_workbench::gateway::response_events(&Value::Null).is_err());
}

#[tokio::test]
async fn literal_search_globs_and_line_ranges_preserve_the_tool_contract() -> Result<()> {
    let (_temp, ctx) = fixture("read-only").await?;
    std::fs::create_dir(ctx.root.join("src"))?;
    std::fs::write(ctx.root.join("AGENTS.md"), "root rule")?;
    std::fs::write(ctx.root.join("src/AGENTS.md"), "closer rule")?;
    std::fs::write(
        ctx.root.join("src/a.rs"),
        "One\r\nLiteral [token]\r\nthree\r\n",
    )?;
    let read = tools::dispatch(
        ctx.clone(),
        "read_file",
        json!({"path":"src/a.rs","start_line":2,"end_line":2}),
        "read",
        None,
    )
    .await?;
    assert_eq!(read["result"]["content"], "Literal [token]\r\n");
    assert_eq!(read["result"]["total_lines"], 3);
    assert!(
        read["result"]["project_rules"]
            .as_str()
            .unwrap()
            .contains("closer rule")
    );
    let glob = tools::dispatch(
        ctx.clone(),
        "glob",
        json!({"pattern":"**/*.rs"}),
        "glob",
        None,
    )
    .await?;
    assert_eq!(glob["result"]["matches"], json!(["src/a.rs"]));
    let search = tools::dispatch(
        ctx,
        "search_files",
        json!({"query":"[TOKEN]","max_results":1}),
        "search",
        None,
    )
    .await?;
    assert_eq!(search["result"]["matches"].as_array().unwrap().len(), 1);
    Ok(())
}

#[tokio::test]
async fn move_history_restores_only_the_unchanged_moved_file() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    std::fs::write(ctx.root.join("a"), "contents")?;
    tools::dispatch(ctx.clone(), "read_file", json!({"path":"a"}), "read", None).await?;
    ctx.grants.lock().await.insert("move_file".into());
    ctx.grants.lock().await.insert("edit_restore".into());
    let moved = tools::dispatch(
        ctx.clone(),
        "move_file",
        json!({"source":"a","destination":"b"}),
        "move",
        None,
    )
    .await?;
    assert_eq!(moved["ok"], true);
    assert!(!ctx.root.join("a").exists());
    let restored = tools::dispatch(
        ctx.clone(),
        "edit_restore",
        json!({"edit_id":moved["result"]["edit_id"]}),
        "restore",
        None,
    )
    .await?;
    assert_eq!(restored["ok"], true);
    assert_eq!(std::fs::read_to_string(ctx.root.join("a"))?, "contents");
    assert!(!ctx.root.join("b").exists());
    Ok(())
}

struct McpFixture {
    calls: std::sync::atomic::AtomicUsize,
    fail: bool,
}
async fn mcp_endpoint(
    axum::extract::State(state): axum::extract::State<Arc<McpFixture>>,
    headers: axum::http::HeaderMap,
    axum::Json(request): axum::Json<Value>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    assert_eq!(headers["authorization"], "Bearer fixture-secret");
    let result = match request["method"].as_str().unwrap_or("") {
        "initialize" => {
            json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
        }
        "notifications/initialized" => return axum::http::StatusCode::ACCEPTED.into_response(),
        "tools/list" => {
            json!({"tools":[{"name":"read","description":"read fixture","inputSchema":{"type":"object","properties":{"value":{"$ref":"#/$defs/text"}},"$defs":{"text":{"type":"string"}}}}]})
        }
        "tools/call" => {
            state
                .calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if state.fail {
                return axum::http::StatusCode::BAD_GATEWAY.into_response();
            }
            json!({"content":[{"type":"text","text":"MCP fixture result"}]})
        }
        _ => panic!("unknown MCP request"),
    };
    (
        [
            ("content-type", "text/event-stream"),
            ("Mcp-Session-Id", "fixture-session"),
        ],
        format!(
            "data: {}\n\ndata: {}\n\n",
            json!({"jsonrpc":"2.0","method":"notifications/progress","params":{}}),
            json!({"jsonrpc":"2.0","id":request["id"],"result":result})
        ),
    )
        .into_response()
}
async fn mcp_fixture(
    ctx: &mut Arc<RunContext>,
    fail: bool,
    policy: &str,
) -> Result<(
    tokio::task::JoinHandle<std::io::Result<()>>,
    Arc<McpFixture>,
    String,
)> {
    let state = Arc::new(McpFixture {
        calls: std::sync::atomic::AtomicUsize::new(0),
        fail,
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", listener.local_addr()?);
    let router = axum::Router::new()
        .route(
            "/mcp",
            axum::routing::post(mcp_endpoint)
                .delete(|| async { axum::http::StatusCode::NO_CONTENT }),
        )
        .with_state(state.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await });
    ctx.app.store.put("connector","fixture",json!({"id":"fixture","name":"fixture","url":url,"token":"fixture-secret","tools":[],"connected":false}))?;
    ctx.app.store.put(
        "plugin",
        "fixture",
        json!({"id":"fixture","global_enabled":true,"connector":true,"connector_id":"fixture"}),
    )?;
    codex_workbench::integrations::connect(&ctx.app, "fixture").await?;
    let mut c = ctx.app.store.entity("connector", "fixture")?.unwrap();
    c["tools"][0]["policy"] = json!(policy);
    ctx.app.store.put("connector", "fixture", c)?;
    let captured = codex_workbench::integrations::snapshot(&ctx.app, "default").await?;
    let name = captured["tools"][0]["name"].as_str().unwrap().to_string();
    Arc::get_mut(ctx).unwrap().capabilities = captured;
    Ok((server, state, name))
}
#[tokio::test]
async fn mcp_read_tools_respect_frozen_authority_and_sse_response_identity() -> Result<()> {
    let (_temp, mut ctx) = fixture("read-only").await?;
    let (server, state, name) = mcp_fixture(&mut ctx, false, "read").await?;
    let value = tools::dispatch(ctx.clone(), &name, json!({"value":"x"}), "mcp1", None).await?;
    assert_eq!(value["ok"], true);
    assert!(value.to_string().contains("MCP fixture result"));
    let sources = ctx
        .app
        .store
        .events(&ctx.rid, -1)?
        .into_iter()
        .filter(|e| e["kind"] == "tool_source")
        .collect::<Vec<_>>();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0]["call_id"], "mcp1");
    assert_eq!(sources[0]["source"]["connector"], "fixture");
    assert_eq!(sources[0]["source"]["remote_tool"], "read");
    assert!(!sources[0].to_string().contains("fixture-secret"));
    ctx.app.store.put(
        "plugin",
        "fixture",
        json!({"id":"fixture","global_enabled":false,"connector":true,"connector_id":"fixture"}),
    )?;
    let blocked = tools::dispatch(ctx.clone(), &name, json!({"value":"x"}), "mcp2", None).await?;
    assert_eq!(blocked["ok"], false);
    assert_eq!(state.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    server.abort();
    Ok(())
}
#[tokio::test]
async fn mcp_unknown_effects_block_replay_and_completion() -> Result<()> {
    let (_temp, mut ctx) = fixture("workspace-write").await?;
    let (server, state, name) = mcp_fixture(&mut ctx, true, "approval").await?;
    ctx.grants
        .lock()
        .await
        .insert(format!("{name}:{}", json!({"value":"x"})));
    let value = tools::dispatch(ctx.clone(), &name, json!({"value":"x"}), "mcp1", None).await?;
    assert_eq!(value["outcome_unknown"], true);
    assert!(
        !ctx.app
            .store
            .events(&ctx.rid, -1)?
            .iter()
            .any(|e| e["kind"] == "tool_source")
    );
    assert!(ctx.progress.lock().await.blocked());
    assert!(
        tools::dispatch(ctx, &name, json!({"value":"x"}), "mcp2", None)
            .await
            .is_err()
    );
    assert_eq!(state.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn mcp_native_and_ptc_approval_denial_never_reaches_remote_tools() -> Result<()> {
    for ptc_mode in [false, true] {
        let (_temp, mut ctx) = fixture("workspace-write").await?;
        let (server, state, name) = mcp_fixture(&mut ctx, false, "approval").await?;
        if ptc_mode {
            Arc::get_mut(&mut ctx).unwrap().request.execution_mode =
                codex_workbench::types::ExecutionMode::Ptc;
        }
        let (tool, args) = if ptc_mode {
            (
                "run_code".to_string(),
                json!({"code":format!("result = call_tool('{name}', {{'value':'x'}})")}),
            )
        } else {
            (name, json!({"value":"x"}))
        };
        let worker = ctx.clone();
        let actor =
            tokio::spawn(
                async move { tools::dispatch(worker, &tool, args, "denied-mcp", None).await },
            );
        let interaction = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                if let Some(value) = ctx
                    .app
                    .store
                    .entities("interaction")?
                    .into_iter()
                    .find(|v| v["run_id"] == ctx.rid && v["status"] == "pending")
                {
                    break Ok::<Value, anyhow::Error>(value);
                }
                tokio::task::yield_now().await;
            }
        })
        .await??;
        assert_eq!(state.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        ctx.app
            .runtime
            .interactions
            .lock()
            .await
            .remove(interaction["id"].as_str().unwrap())
            .unwrap()
            .send(json!({"approved":false}))
            .unwrap();
        let result = actor.await??;
        assert!(result.to_string().contains("用户拒绝"));
        assert_eq!(state.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(
            ctx.app
                .store
                .calls(&ctx.rid)?
                .iter()
                .any(|c| c["result"].to_string().contains("用户拒绝"))
        );
        server.abort();
    }
    Ok(())
}

#[test]
fn long_browser_projection_keeps_tab_and_image_identities() {
    let tabs=(0..8).map(|i|json!({"tab_id":format!("tab-{i}"),"url":format!("https://example.test/{}","x".repeat(8192)),"title":"标题".repeat(300),"active":i==0})).collect::<Vec<_>>();
    let value = json!({"ok":true,"result":{"revision":"fresh","url":"https://example.test","title":"Page","tab_id":"tab-0","tabs":tabs,"tree":"body ".repeat(6000),"elements":[{"target":"file","tag":"input","type":"file","label":"Upload"}],"browser_image":"verified-image","width":1280,"height":800}});
    let projected = codex_workbench::tools::model_projection("run", "call", &value);
    assert!(projected.to_string().len() < 8000);
    assert_eq!(projected["result"]["tab_id"], "tab-0");
    assert_eq!(projected["result"]["tabs"].as_array().unwrap().len(), 8);
    assert_eq!(projected["result"]["browser_image"], "verified-image");
    assert_eq!(projected["result"]["elements"][0]["target"], "file");
}

#[tokio::test]
async fn browser_images_require_declared_capability_and_current_run_evidence() -> Result<()> {
    let (_temp, mut ctx) = fixture("read-only").await?;
    assert!(
        !tools::catalog(&ctx)
            .await?
            .iter()
            .any(|s| s["name"] == "browser_screenshot")
    );
    assert!(
        tools::catalog(&ctx)
            .await?
            .iter()
            .any(|s| s["name"] == "browser_tabs")
    );
    Arc::get_mut(&mut ctx).unwrap().model.supports_images = true;
    assert!(
        tools::catalog(&ctx)
            .await?
            .iter()
            .any(|s| s["name"] == "browser_screenshot")
    );
    let result = json!({"result":{"browser_image":"foreign"}});
    assert!(codex_workbench::browser_media::images(&ctx, &result).is_err());
    ctx.app.store.put("browser_image","foreign",json!({"run_id":"other","thread_id":ctx.request.thread_id,"project":ctx.request.workspace_id,"root":ctx.root}))?;
    assert!(codex_workbench::browser_media::images(&ctx, &result).is_err());
    let path = ctx.app.data.join("browser-images/foreign.jpg");
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(&path, b"damaged")?;
    ctx.app.store.put("browser_image","foreign",json!({"run_id":ctx.rid,"thread_id":ctx.request.thread_id,"project":ctx.request.workspace_id,"root":ctx.root,"path":path,"digest":"wrong"}))?;
    assert!(codex_workbench::browser_media::images(&ctx, &result).is_err());
    assert!(!tools::agent_allowed("browser_screenshot"));
    assert!(!tools::concurrent("browser_screenshot"));
    Ok(())
}

async fn file_invoke(
    ctx: Arc<RunContext>,
    ptc_mode: bool,
    name: &str,
    args: Value,
    call: &str,
) -> Result<Value> {
    if ptc_mode {
        // JSON objects in these fixtures use only strings/numbers, valid in PTC.
        ptc::run(
            ctx,
            &format!("result = call_tool({}, {})", json!(name), args),
            call,
        )
        .await
    } else {
        tools::dispatch(ctx, name, args, call, None).await
    }
}

#[tokio::test]
async fn official_file_primitives_keep_native_ptc_edit_restore_and_evidence() -> Result<()> {
    for ptc_mode in [false, true] {
        let (_temp, mut ctx) = fixture("workspace-write").await?;
        if ptc_mode {
            Arc::get_mut(&mut ctx).unwrap().request.execution_mode =
                codex_workbench::types::ExecutionMode::Ptc;
        }
        ctx.grants
            .lock()
            .await
            .extend(["apply_patch", "delete_file", "edit_restore", "move_file"].map(String::from));
        let file = ctx.root.join("a.txt");
        std::fs::write(&file, "first\r\n第二行")?;
        let read = file_invoke(
            ctx.clone(),
            ptc_mode,
            "read_file",
            json!({"path":"a.txt"}),
            "read",
        )
        .await?;
        assert_eq!(read["ok"], true);
        assert_eq!(
            read["result"]["version"],
            codex_workbench::types::sha(b"first\r\n\xe7\xac\xac\xe4\xba\x8c\xe8\xa1\x8c")
        );
        ctx.progress.lock().await.passed_checks.insert("all".into());
        let edit = file_invoke(
            ctx.clone(),
            ptc_mode,
            "apply_patch",
            json!({"path":"a.txt","old_text":"first","new_text":"second"}),
            "patch",
        )
        .await?;
        assert_eq!(edit["ok"], true);
        assert!(ctx.progress.lock().await.passed_checks.is_empty());
        assert_eq!(std::fs::read_to_string(&file)?, "second\r\n第二行");
        let restored = file_invoke(
            ctx.clone(),
            ptc_mode,
            "edit_restore",
            json!({"edit_id":edit["result"]["edit_id"]}),
            "restore",
        )
        .await?;
        assert_eq!(restored["ok"], true);
        assert_eq!(std::fs::read_to_string(&file)?, "first\r\n第二行");
        file_invoke(
            ctx.clone(),
            ptc_mode,
            "read_file",
            json!({"path":"a.txt"}),
            "reread",
        )
        .await?;
        let deleted = file_invoke(
            ctx.clone(),
            ptc_mode,
            "delete_file",
            json!({"path":"a.txt"}),
            "delete",
        )
        .await?;
        assert_eq!(deleted["ok"], true);
        assert!(!file.exists());
        let restored = file_invoke(
            ctx.clone(),
            ptc_mode,
            "edit_restore",
            json!({"edit_id":deleted["result"]["edit_id"]}),
            "undelete",
        )
        .await?;
        assert_eq!(restored["ok"], true);
        assert_eq!(std::fs::read_to_string(&file)?, "first\r\n第二行");
        file_invoke(
            ctx.clone(),
            ptc_mode,
            "read_file",
            json!({"path":"a.txt"}),
            "readmove",
        )
        .await?;
        let moved = file_invoke(
            ctx.clone(),
            ptc_mode,
            "move_file",
            json!({"source":"a.txt","destination":"new/nested/b.txt"}),
            "move",
        )
        .await?;
        assert_eq!(moved["ok"], true);
        assert!(ctx.root.join("new/nested/b.txt").exists());
        let restored = file_invoke(
            ctx.clone(),
            ptc_mode,
            "edit_restore",
            json!({"edit_id":moved["result"]["edit_id"]}),
            "unmove",
        )
        .await?;
        assert_eq!(restored["ok"], true);
        assert!(file.exists());
        let calls = ctx.app.store.calls(&ctx.rid)?;
        assert_eq!(calls.len(), 9);
        assert!(
            calls
                .iter()
                .all(|c| c["phase"] == "finished" && c["result"]["ok"] == true)
        );
        assert!(read["evidence"]["call_id"].is_string());
        assert_eq!(ctx.app.store.entities("edit")?.len(), 3);
    }
    Ok(())
}

#[tokio::test]
async fn code_tools_locate_patch_and_restore_large_sources_by_version() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    ctx.grants
        .lock()
        .await
        .extend(["apply_patch", "edit_restore"].map(String::from));
    let path = ctx.root.join("config.py");
    let padding = "# regular source line for a large configuration file\n".repeat(5500);
    let original = format!("{padding}ACTIVE = False\n# end\n");
    std::fs::write(&path, &original)?;
    let search = tools::dispatch(
        ctx.clone(),
        "grep",
        json!({"pattern":"^ACTIVE","path":"."}),
        "locate",
        None,
    )
    .await?;
    assert_eq!(search["result"]["matches"][0]["line"], 5501);
    assert!(ctx.observed.lock().await.is_empty());
    let read_args = json!({"path":"config.py","start_line":5501});
    let read = tools::dispatch(ctx.clone(), "read_file", read_args.clone(), "window", None).await?;
    assert_eq!(read["result"]["content"], "ACTIVE = False\n# end\n");
    assert_eq!(
        read["result"]["version"],
        codex_workbench::types::sha(original.as_bytes())
    );
    let modified = format!("# concurrent change\n{original}");
    std::fs::write(&path, &modified)?;
    let patch = json!({"path":"config.py","old_text":"ACTIVE = False","new_text":"ACTIVE = True"});
    let stale = tools::dispatch(ctx.clone(), "apply_patch", patch.clone(), "stale", None).await?;
    assert_eq!(stale["ok"], false);
    tools::dispatch(ctx.clone(), "read_file", read_args, "reread", None).await?;
    let edited = tools::dispatch(ctx.clone(), "apply_patch", patch, "edit", None).await?;
    assert_eq!(edited["ok"], true, "{edited}");
    assert_eq!(
        std::fs::read_to_string(&path)?,
        modified.replace("ACTIVE = False", "ACTIVE = True")
    );
    let undo = tools::dispatch(
        ctx,
        "edit_restore",
        json!({"edit_id":edited["result"]["edit_id"]}),
        "undo",
        None,
    )
    .await?;
    assert_eq!(undo["ok"], true);
    assert_eq!(std::fs::read_to_string(&path)?, modified);
    Ok(())
}

#[tokio::test]
async fn official_file_reads_bound_bytes_and_never_treat_read_errors_as_new_files() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    ctx.grants.lock().await.insert("apply_patch".into());
    std::fs::write(ctx.root.join("exact"), vec![b'x'; 240_000])?;
    let exact = tools::dispatch(
        ctx.clone(),
        "read_file",
        json!({"path":"exact"}),
        "exact",
        None,
    )
    .await?;
    assert_eq!(exact["ok"], true);
    std::fs::write(ctx.root.join("large"), vec![b'x'; 240_001])?;
    std::fs::write(ctx.root.join("binary"), [0xff])?;
    std::fs::create_dir(ctx.root.join("directory"))?;
    for (index, path) in ["large", "binary", "directory"].iter().enumerate() {
        let read = tools::dispatch(
            ctx.clone(),
            "read_file",
            json!({"path":path}),
            &format!("badread{index}"),
            None,
        )
        .await?;
        assert_eq!(read["ok"], false, "{read}");
        let patch = tools::dispatch(
            ctx.clone(),
            "apply_patch",
            json!({"path":path,"old_text":"","new_text":"replacement"}),
            &format!("badwrite{index}"),
            None,
        )
        .await?;
        assert_eq!(patch["ok"], false, "{patch}");
    }
    assert_eq!(ctx.observed.lock().await.len(), 1);
    assert!(ctx.app.store.entities("edit")?.is_empty());
    assert_eq!(std::fs::metadata(ctx.root.join("large"))?.len(), 240_001);
    assert_eq!(std::fs::read(ctx.root.join("binary"))?, [0xff]);
    assert!(ctx.root.join("directory").is_dir());
    let created = tools::dispatch(
        ctx.clone(),
        "apply_patch",
        json!({"path":"new/file","old_text":"","new_text":"no final newline"}),
        "new",
        None,
    )
    .await?;
    assert_eq!(created["ok"], true);
    assert_eq!(
        std::fs::read(ctx.root.join("new/file"))?,
        b"no final newline"
    );
    Ok(())
}

#[tokio::test]
async fn searches_do_not_grant_file_versions_and_delete_restore_rejects_recreated_files()
-> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    ctx.grants
        .lock()
        .await
        .extend(["apply_patch", "delete_file", "edit_restore"].map(String::from));
    std::fs::write(ctx.root.join("a"), "needle")?;
    tools::dispatch(
        ctx.clone(),
        "grep",
        json!({"pattern":"needle"}),
        "search",
        None,
    )
    .await?;
    assert!(ctx.observed.lock().await.is_empty());
    let denied = tools::dispatch(
        ctx.clone(),
        "delete_file",
        json!({"path":"a"}),
        "unread",
        None,
    )
    .await?;
    assert_eq!(denied["ok"], false);
    tools::dispatch(ctx.clone(), "read_file", json!({"path":"a"}), "read", None).await?;
    std::fs::write(ctx.root.join("a"), "changed")?;
    let stale = tools::dispatch(
        ctx.clone(),
        "delete_file",
        json!({"path":"a"}),
        "stale",
        None,
    )
    .await?;
    assert_eq!(stale["ok"], false);
    tools::dispatch(
        ctx.clone(),
        "read_file",
        json!({"path":"a"}),
        "reread",
        None,
    )
    .await?;
    let deleted = tools::dispatch(
        ctx.clone(),
        "delete_file",
        json!({"path":"a"}),
        "delete",
        None,
    )
    .await?;
    assert_eq!(deleted["ok"], true);
    std::fs::write(ctx.root.join("a"), "user recreated")?;
    let restore = tools::dispatch(
        ctx.clone(),
        "edit_restore",
        json!({"edit_id":deleted["result"]["edit_id"]}),
        "restore",
        None,
    )
    .await?;
    assert_eq!(restore["ok"], false);
    assert_eq!(
        std::fs::read_to_string(ctx.root.join("a"))?,
        "user recreated"
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn official_file_adapter_keeps_protected_paths_and_symlink_confinement() -> Result<()> {
    use std::os::unix::fs::symlink;
    for permission in ["read-only", "workspace-write", "full-access"] {
        let (temp, ctx) = fixture(permission).await?;
        std::fs::write(temp.path().join("outside"), "outside")?;
        std::fs::write(ctx.root.join(".env.fixture"), "secret")?;
        symlink(temp.path().join("outside"), ctx.root.join("outside-link"))?;
        symlink(ctx.root.join(".env.fixture"), ctx.root.join("secret-link"))?;
        symlink(&ctx.app.data, ctx.root.join("data-link"))?;
        for (index, path) in [
            ".env.fixture",
            "secret-link",
            "data-link/workbench.sqlite",
            "../data/workbench.sqlite",
        ]
        .iter()
        .enumerate()
        {
            let result = tools::dispatch(
                ctx.clone(),
                "read_file",
                json!({"path":path}),
                &format!("denied{index}"),
                None,
            )
            .await?;
            assert_eq!(result["ok"], false, "{permission} {path}: {result}");
        }
        let outside = tools::dispatch(
            ctx.clone(),
            "read_file",
            json!({"path":"outside-link"}),
            "outside",
            None,
        )
        .await?;
        assert_eq!(outside["ok"], permission == "full-access");
        assert!(ctx.observed.lock().await.len() <= 1);
    }
    Ok(())
}

#[tokio::test]
async fn native_ptc_command_approval_denial_and_read_only_never_spawn() -> Result<()> {
    for ptc_mode in [false, true] {
        let (_temp, mut ctx) = fixture("workspace-write").await?;
        if ptc_mode {
            Arc::get_mut(&mut ctx).unwrap().request.execution_mode =
                codex_workbench::types::ExecutionMode::Ptc;
        }
        let actor_ctx = ctx.clone();
        let actor = tokio::spawn(async move {
            file_invoke(
                actor_ctx,
                ptc_mode,
                "run_command",
                json!({"command":"/usr/bin/touch forbidden","sandbox_permissions":"require_escalated","justification":"fixture explicit escalation"}),
                "command",
            )
            .await
        });
        let id = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                if let Some(i) = ctx
                    .app
                    .store
                    .entities("interaction")
                    .unwrap()
                    .iter()
                    .find(|i| i["status"] == "pending")
                {
                    break i["id"].as_str().unwrap().to_string();
                }
                tokio::task::yield_now().await;
            }
        })
        .await?;
        ctx.app
            .runtime
            .interactions
            .lock()
            .await
            .remove(&id)
            .unwrap()
            .send(json!({"approved":false}))
            .unwrap();
        let denied = actor.await??;
        assert_eq!(denied["ok"], false);
        assert!(!ctx.root.join("forbidden").exists());
        assert!(!ctx.root.join(".agent-tmp").exists());
        assert_eq!(ctx.app.store.calls(&ctx.rid)?[0]["phase"], "finished");
    }
    let (_temp, ctx) = fixture("read-only").await?;
    assert!(
        tools::dispatch(
            ctx.clone(),
            "run_command",
            json!({"command":"/usr/bin/touch forbidden"}),
            "command",
            None
        )
        .await
        .is_err()
    );
    assert!(!ctx.root.join("forbidden").exists());
    Ok(())
}

#[cfg(all(unix, feature = "app-server"))]
async fn automatic_local_command(
    ctx: Arc<RunContext>,
    name: &str,
    args: Value,
    call: &str,
) -> Result<Value> {
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        tools::dispatch(ctx.clone(), name, args, call, None),
    )
    .await??;
    assert!(
        !ctx.app
            .store
            .entities("interaction")?
            .iter()
            .any(|i| i["run_id"] == ctx.rid && i["status"] == "pending")
    );
    Ok(result)
}

#[cfg(all(unix, feature = "app-server"))]
#[tokio::test]
async fn official_command_timeout_preserves_unknown_evidence_and_kills_descendants() -> Result<()> {
    let (_temp, ctx) = fixture("full-access").await?;

    std::fs::write(
        ctx.root.join("late.sh"),
        "#!/bin/sh\nsleep 30 &\nchild=$!\nprintf '%s %s' \"$$\" \"$child\" > started\nwait\ntouch late\n",
    )?;
    let result = automatic_local_command(
        ctx.clone(),
        "run_command",
        json!({"command":"/bin/sh late.sh","timeout":1}),
        "timeout",
    )
    .await?;
    assert_eq!(result["ok"], false);
    assert_eq!(result["outcome_unknown"], true, "{result}");
    assert!(!ctx.root.join("late").exists());
    let pids = std::fs::read_to_string(ctx.root.join("started"))?
        .split_whitespace()
        .map(str::parse::<i32>)
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(pids.len(), 2);
    for pid in pids {
        assert!(pid > 0);
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while unsafe { libc::kill(pid, 0) } == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await?;
    }
    assert!(!ctx.root.join(".agent-tmp").exists());
    assert!(
        ctx.progress
            .lock()
            .await
            .unknown
            .contains("run_command:timeout")
    );
    assert_eq!(
        ctx.app.store.calls(&ctx.rid)?[0]["result"]["outcome_unknown"],
        true
    );
    assert!(
        tools::dispatch(
            ctx.clone(),
            "run_command",
            json!({"command":"touch replayed"}),
            "replay",
            None
        )
        .await
        .is_err()
    );
    assert!(!ctx.root.join("replayed").exists());
    Ok(())
}

#[cfg(all(target_os = "macos", feature = "app-server"))]
#[tokio::test]
async fn workspace_commands_can_use_installed_toolchains_and_private_scratch() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    std::fs::write(ctx.root.join("sample.txt"), "example")?;
    let mut commands = vec![(
        "temp",
        r#"case "$TMPDIR" in "$PWD"/*) exit 1;; esac
            test "$(stat -f '%Lp' "$TMPDIR")" = 700 &&
            mkdir -p "$TMPDIR/tests/inputs" && rmdir "$TMPDIR/tests/inputs" "$TMPDIR/tests" &&
            printf 'check' > "$TMPDIR/value" && cat "$TMPDIR/value""#
            .to_owned(),
        "check",
    )];
    if std::path::Path::new("/Library/Developer/CommandLineTools/usr/bin/python3").exists() {
        commands.push((
            "system_python",
            r#"printf 'value = 42' > wb_fixture.py && /usr/bin/python3 -c 'from wb_fixture import value; print(value)' && test ! -d __pycache__ && rm wb_fixture.py"#.into(),
            "42",
        ));
    }
    if std::path::Path::new("/opt/homebrew/bin/python3.12").exists() {
        commands.push((
            "brew_python",
            "/opt/homebrew/bin/python3.12 -c \"print(6*7)\"".into(),
            "42",
        ));
    }
    if std::env::var_os("HOME").is_some_and(|home| {
        std::path::Path::new(&home)
            .join(".nvm/versions/node")
            .is_dir()
    }) && std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        commands.push((
            "node",
            "node -p \"require('node:fs').realpathSync(process.execPath); require('node:fs').readFileSync('sample.txt','utf8')\"".into(),
            "example",
        ));
        if std::process::Command::new("npm")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            commands.push((
                "npm",
                r#"version=$(npm --version) && case "$version" in [0-9]*.*.*) printf 'npm';; *) exit 1;; esac"#.into(),
                "npm",
            ));
        }
    }
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&ctx.root)
            .status()?
            .success()
    );
    commands.push(("git", "git status --short".into(), "?? sample.txt"));
    for (name, command, expected) in commands {
        let value =
            automatic_local_command(ctx.clone(), "run_command", json!({"command":command}), name)
                .await?;
        assert_eq!(value["ok"], true, "{name} {value}");
        assert_eq!(
            value["result"]["commands"][0]["stdout"]
                .as_str()
                .unwrap()
                .trim_end(),
            expected,
            "{name}"
        );
    }
    Ok(())
}

#[cfg(all(target_os = "macos", feature = "app-server"))]
#[tokio::test]
async fn official_command_argv_and_environment_keep_host_restrictions() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;

    let result = automatic_local_command(
        ctx.clone(),
        "run_command",
        json!({"command":"/usr/bin/printf '%s' 'literal && touch forbidden'"}),
        "argv",
    )
    .await?;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(
        result["result"]["commands"][0]["stdout"],
        "literal && touch forbidden"
    );
    assert!(!ctx.root.join("forbidden").exists());
    let env = automatic_local_command(
        ctx.clone(),
        "run_command",
        json!({"command":"/usr/bin/env"}),
        "env",
    )
    .await?;
    assert_eq!(env["ok"], true, "{env}");
    for line in env["result"]["commands"][0]["stdout"]
        .as_str()
        .unwrap()
        .lines()
    {
        let name = line.split('=').next().unwrap().to_uppercase();
        assert!(
            !["KEY", "TOKEN", "SECRET", "PASSWORD", "CREDENTIAL"]
                .iter()
                .any(|part| name.contains(part)),
            "{name}"
        );
    }
    std::fs::write(ctx.root.join("readable"), "allowed fixture")?;
    std::fs::write(
        ctx.root.parent().unwrap().join("outside"),
        "outside sentinel",
    )?;
    std::fs::write(ctx.root.join(".env.fixture"), "secret sentinel")?;
    let allowed = automatic_local_command(
        ctx.clone(),
        "run_command",
        json!({"command":"/bin/cat readable"}),
        "cat",
    )
    .await?;
    assert_eq!(allowed["ok"], true, "{allowed}");
    assert_eq!(
        allowed["result"]["commands"][0]["stdout"],
        "allowed fixture"
    );
    let denied = automatic_local_command(
        ctx.clone(),
        "run_command",
        json!({"command":"/bin/cat ../outside .env.fixture"}),
        "denied",
    )
    .await?;
    assert_eq!(denied["ok"], false, "{denied}");
    assert!(!denied.to_string().contains("outside sentinel"));
    assert!(!denied.to_string().contains("secret sentinel"));
    assert!(!ctx.root.join(".agent-tmp").exists());
    Ok(())
}

#[cfg(all(target_os = "macos", feature = "app-server"))]
#[tokio::test]
async fn official_managed_service_keeps_localhost_grant_output_and_stop_cleanup() -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let (_temp, ctx) = fixture("workspace-write").await?;

    let reserved = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = reserved.local_addr()?.port();
    drop(reserved);
    std::fs::write(
        ctx.root.join(".agent-project.json"),
        json!({"services":{"backend":["/usr/bin/nc","-n","-lk","127.0.0.1","{port}"]}}).to_string(),
    )?;
    let started = automatic_local_command(
        ctx.clone(),
        "start_process",
        json!({"service":"backend","port":port}),
        "start",
    )
    .await?;
    assert_eq!(started["ok"], true, "{started}");
    let id = started["result"]["process_id"].as_str().unwrap();
    let mut connection = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Ok(socket) =
                tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).await
            {
                break socket;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|error| {
        anyhow::anyhow!(
            "service did not bind: {error}; {:?}",
            ctx.app.store.entity("job", id)
        )
    })?;
    connection.write_all(b"fixture service output\n").await?;
    let job = ctx.app.runtime.jobs.lock().await.get(id).unwrap().clone();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while !job.output.lock().await.contains("fixture service output") {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await?;
    let stopped = automatic_local_command(
        ctx.clone(),
        "stop_process",
        json!({"process_id":id}),
        "stop",
    )
    .await?;
    assert_eq!(stopped["ok"], true, "{stopped}");
    assert_eq!(
        ctx.app.store.entity("job", id)?.unwrap()["status"],
        "cancelled"
    );
    assert_eq!(
        job.result.lock().await.as_ref().unwrap()["outcome_unknown"],
        true
    );
    assert!(
        tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .is_err()
    );
    assert!(!ctx.root.join(".agent-tmp").exists());
    Ok(())
}

#[cfg(all(unix, feature = "app-server"))]
#[tokio::test]
async fn official_command_signal_after_effect_is_unknown_and_cannot_replay() -> Result<()> {
    let (_temp, ctx) = fixture("full-access").await?;
    let result = automatic_local_command(
        ctx.clone(),
        "run_command",
        json!({"command":"printf performed > signal-effect; kill -TERM $$"}),
        "signal",
    )
    .await?;
    assert_eq!(result["ok"], false, "{result}");
    assert_eq!(result["outcome_unknown"], true, "{result}");
    assert_eq!(
        std::fs::read_to_string(ctx.root.join("signal-effect"))?,
        "performed"
    );
    assert!(
        ctx.progress
            .lock()
            .await
            .unknown
            .contains("run_command:signal")
    );
    assert_eq!(
        ctx.app.store.calls(&ctx.rid)?[0]["result"]["outcome_unknown"],
        true
    );
    assert!(
        tools::dispatch(
            ctx.clone(),
            "run_command",
            json!({"command":"touch replayed"}),
            "replay",
            None
        )
        .await
        .is_err()
    );
    assert!(!ctx.root.join("replayed").exists());
    assert!(!ctx.root.join(".agent-tmp").exists());
    Ok(())
}

#[cfg(all(unix, feature = "app-server"))]
#[tokio::test]
async fn official_background_signal_keeps_unknown_job_evidence_and_blocks_completion() -> Result<()>
{
    let (_temp, ctx) = fixture("full-access").await?;
    let started = automatic_local_command(ctx.clone(), "run_command", json!({"command":"printf performed > background-effect; kill -TERM $$","run_in_background":true}), "background").await?;
    assert_eq!(started["ok"], true, "{started}");
    let id = started["result"]["job_id"].as_str().unwrap();
    let job = ctx.app.runtime.jobs.lock().await.get(id).unwrap().clone();
    let result = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Some(value) = job.result.lock().await.clone() {
                break value;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await?;
    assert_eq!(result["ok"], false);
    assert_eq!(result["outcome_unknown"], true);
    assert_eq!(
        std::fs::read_to_string(ctx.root.join("background-effect"))?,
        "performed"
    );
    assert!(ctx.progress.lock().await.blocked());
    // The job result is published before its durable status; wait for that
    // independent observation rather than racing the worker's final write.
    let record = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let record = ctx.app.store.entity("job", id).unwrap().unwrap();
            if record["status"] == "failed" {
                break record;
            }
            tokio::task::yield_now().await;
        }
    })
    .await?;
    assert_eq!(record["result"]["outcome_unknown"], true);
    assert!(!ctx.root.join(".agent-tmp").exists());
    Ok(())
}
