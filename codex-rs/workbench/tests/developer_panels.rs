#![allow(clippy::unwrap_used)]
use anyhow::Result;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use codex_workbench::{Workbench, worktrees};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
use tower::ServiceExt;

fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>)> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("project");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(t.path().join("data"), root)?;
    Ok((t, app))
}
async fn api(app: &Arc<Workbench>, method: &str, path: &str, body: Value) -> Result<(u16, Value)> {
    let response = codex_workbench::api::router(app.clone(), "missing".into())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(format!("/api/runtime/projects/default/dev/{path}"))
                .header("content-type", "application/json")
                .body(if body.is_null() {
                    Body::empty()
                } else {
                    Body::from(body.to_string())
                })?,
        )
        .await?;
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 8_000_000).await?;
    Ok((status, serde_json::from_slice(&bytes)?))
}
async fn ok(app: &Arc<Workbench>, method: &str, path: &str, body: Value) -> Result<Value> {
    let (status, value) = api(app, method, path, body).await?;
    assert_eq!(status, 200, "{value}");
    Ok(value)
}

#[tokio::test]
async fn file_panel_search_is_scoped_bounded_read_only_and_searches_unexpanded_paths() -> Result<()>
{
    let (_temp, app) = fixture()?;
    let root = app.default_workspace.clone();
    std::fs::create_dir_all(root.join("deep/nested"))?;
    std::fs::write(
        root.join("deep/nested/CrLf.ts"),
        "Needle here\nneedle again\nneedless\n",
    )?;
    std::fs::write(root.join("other.txt"), "needle\n")?;
    std::fs::write(root.join(".env"), "needle PRIVATE\n")?;
    std::fs::create_dir_all(root.join("node_modules/pkg"))?;
    std::fs::write(root.join("node_modules/pkg/hidden.txt"), "needle\n")?;
    let before = std::fs::read(root.join("deep/nested/CrLf.ts"))?;
    let names = ok(&app, "GET", "files/search?q=dpcrlf&kind=path", Value::Null).await?;
    assert_eq!(names["results"][0]["path"], "deep/nested/CrLf.ts");
    let content = ok(
        &app,
        "GET",
        "files/search?q=needle&kind=content&glob=*.ts&word=true",
        Value::Null,
    )
    .await?;
    assert_eq!(content["results"].as_array().unwrap().len(), 2);
    assert_eq!(content["results"][0]["line"], 1);
    assert_eq!(content["results"][0]["column"], 1);
    let exact = ok(
        &app,
        "GET",
        "files/search?q=Needle&kind=content&case_sensitive=true",
        Value::Null,
    )
    .await?;
    assert_eq!(exact["results"].as_array().unwrap().len(), 1);
    let limited = ok(
        &app,
        "GET",
        "files/search?q=needle&kind=content&limit=1",
        Value::Null,
    )
    .await?;
    assert_eq!(limited["results"].as_array().unwrap().len(), 1);
    assert_eq!(limited["limited"], true);
    let all = ok(
        &app,
        "GET",
        "files/search?q=needle&kind=content",
        Value::Null,
    )
    .await?;
    assert!(
        !all["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["path"] == ".env" || v["path"].as_str().unwrap().contains("node_modules"))
    );
    assert_eq!(
        api(
            &app,
            "GET",
            "files/search?q=%5B&regex=true&kind=content",
            Value::Null
        )
        .await?
        .0,
        400
    );
    assert_eq!(
        api(&app, "GET", "files/search?q=needle&limit=0", Value::Null)
            .await?
            .0,
        400
    );
    assert_eq!(
        api(
            &app,
            "GET",
            "files/search?q=needle&thread_id=unknown",
            Value::Null
        )
        .await?
        .0,
        404
    );
    assert_eq!(std::fs::read(root.join("deep/nested/CrLf.ts"))?, before);
    let extra = root.parent().unwrap().join("extra");
    std::fs::create_dir(&extra)?;
    std::fs::write(extra.join("extra.txt"), "EXTRA_ONLY_MARKER\n")?;
    let response = codex_workbench::api::router(app.clone(), "missing".into()).oneshot(
        Request::builder().method("PATCH").uri("/api/runtime/projects/default").header("content-type", "application/json").body(Body::from(json!({"folders":[{"path":root},{"path":extra}],"primary_path":root,"reviewed":true}).to_string()))?
    ).await?;
    assert_eq!(response.status(), 200);
    let extra_matches = ok(
        &app,
        "GET",
        "files/search?q=EXTRA_ONLY_MARKER&kind=content",
        Value::Null,
    )
    .await?;
    assert_eq!(extra_matches["results"].as_array().unwrap().len(), 1);
    assert!(
        extra_matches["results"][0]["path"]
            .as_str()
            .unwrap()
            .starts_with("@root/")
    );
    Ok(())
}
async fn init_git(root: &Path) -> Result<()> {
    for args in [
        &["init"][..],
        &["config", "user.name", "Fixture"],
        &["config", "user.email", "fixture@example.invalid"],
    ] {
        worktrees::git(root, args, None).await?;
    }
    Ok(())
}

#[tokio::test]
async fn context_git_summary_counts_net_head_changes_and_excludes_protected_paths() -> Result<()> {
    let (_t, app) = fixture()?;
    let root = &app.default_workspace;
    init_git(root).await?;
    std::fs::write(root.join("code.txt"), "one\ntwo\n")?;
    std::fs::write(root.join(".env"), "protected\n")?;
    worktrees::git(root, &["add", "code.txt", ".env"], None).await?;
    let initial = ok(&app, "GET", "git/summary", Value::Null).await?;
    assert_eq!(initial["basis"], "index");
    assert_eq!(initial["additions"], 2);
    worktrees::git(root, &["commit", "-m", "fixture"], None).await?;
    std::fs::write(root.join("code.txt"), "one\nstaged\n")?;
    worktrees::git(root, &["add", "code.txt"], None).await?;
    std::fs::write(root.join("code.txt"), "one\nchanged\nextra\n")?;
    std::fs::write(root.join(".env"), "protected\nnever counted\n")?;
    std::fs::write(root.join("untracked.txt"), "not counted as tracked lines\n")?;
    let summary = ok(&app, "GET", "git/summary", Value::Null).await?;
    assert_eq!(summary["basis"], "head");
    assert_eq!(summary["additions"], 2);
    assert_eq!(summary["deletions"], 1);
    assert_eq!(summary["files"], 2);
    assert_eq!(summary["untracked_files"], 1);
    assert_eq!(summary["hidden"], 1);
    assert!(!summary.to_string().contains("never counted"));
    assert_eq!(
        std::fs::read_to_string(root.join("code.txt"))?,
        "one\nchanged\nextra\n"
    );
    Ok(())
}
#[tokio::test]
async fn saves_are_versioned_atomic_and_preserve_external_edits() -> Result<()> {
    let (_t, app) = fixture()?;
    let file = app.default_workspace.join("readme.txt");
    std::fs::write(&file, "initial\r\n中文\r\n")?;
    let old = ok(&app, "GET", "files?path=readme.txt", Value::Null).await?;
    let body = json!({"root":old["root"],"path":"readme.txt","version":old["version"],"content":"saved\r\n中文\r\n"});
    let saved = ok(&app, "PUT", "files", body.clone()).await?;
    assert_eq!(saved["content"], "saved\r\n中文\r\n");
    assert_ne!(saved["version"], old["version"]);
    std::fs::write(&file, "external")?;
    assert_eq!(api(&app, "PUT", "files", body).await?.0, 400);
    assert_eq!(std::fs::read_to_string(&file)?, "external");
    let create = json!({"root":old["root"],"path":"new.txt","create":true,"content":"new"});
    ok(&app, "PUT", "files", create.clone()).await?;
    assert_eq!(api(&app, "PUT", "files", create).await?.0, 400);
    for path in ["../outside", ".env", ".git/config", "auth.json"] {
        let b = json!({"root":old["root"],"path":path,"create":true,"content":"no"});
        assert_eq!(api(&app, "PUT", "files", b).await?.0, 400);
    }
    let b = json!({"root":"/wrong","path":"another","create":true,"content":"no"});
    assert_eq!(api(&app, "PUT", "files", b).await?.0, 400);
    assert!(!std::fs::read_dir(&app.default_workspace)?.any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".workbench-save-")
    }));
    Ok(())
}
#[tokio::test]
async fn file_limits_protection_and_model_running_are_enforced() -> Result<()> {
    let (_t, app) = fixture()?;
    let root = &app.default_workspace;
    std::fs::write(root.join("binary"), [0, 1, 2])?;
    std::fs::write(root.join("large"), vec![b'a'; 1_000_001])?;
    std::fs::write(root.join(".env"), "secret")?;
    for path in ["binary", "large", ".env"] {
        assert_eq!(
            api(&app, "GET", &format!("files?path={path}"), Value::Null)
                .await?
                .0,
            400
        );
    }
    let listing = ok(&app, "GET", "files", Value::Null).await?;
    assert!(
        !listing["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == ".env")
    );
    app.store.put(
        "thread",
        "other",
        json!({"id":"other","workspace_id":"other"}),
    )?;
    assert_eq!(
        api(&app, "GET", "files?thread_id=other", Value::Null)
            .await?
            .0,
        400
    );
    let request = serde_json::from_value(json!({"prompt":"fixture","thread_id":"active"}))?;
    app.store.create_run(&request, None)?;
    let body = json!({"root":root,"path":"new","create":true,"content":"blocked"});
    assert_eq!(api(&app, "PUT", "files", body).await?.0, 409);
    let body = json!({"root":root,"request_id":"blocked"});
    assert_eq!(api(&app, "POST", "terminals", body).await?.0, 409);
    Ok(())
}
#[cfg(unix)]
#[tokio::test]
async fn symlinks_are_read_only_and_cannot_escape_scope() -> Result<()> {
    let (t, app) = fixture()?;
    std::fs::write(app.default_workspace.join("real"), "keep")?;
    std::fs::write(t.path().join("outside"), "private")?;
    std::os::unix::fs::symlink("real", app.default_workspace.join("link"))?;
    std::os::unix::fs::symlink(
        t.path().join("outside"),
        app.default_workspace.join("escape"),
    )?;
    let file = ok(&app, "GET", "files?path=link", Value::Null).await?;
    let body = json!({"root":file["root"],"path":"link","version":file["version"],"content":"bad"});
    assert_eq!(api(&app, "PUT", "files", body).await?.0, 400);
    assert_eq!(
        api(&app, "GET", "files?path=escape", Value::Null).await?.0,
        400
    );
    assert_eq!(
        std::fs::read_to_string(app.default_workspace.join("real"))?,
        "keep"
    );
    Ok(())
}
#[tokio::test]
async fn git_diff_stage_unstage_comments_and_stale_snapshots() -> Result<()> {
    let (_t, app) = fixture()?;
    let root = &app.default_workspace;
    init_git(root).await?;
    std::fs::write(root.join("code.txt"), "before\n")?;
    worktrees::git(root, &["add", "code.txt"], None).await?;
    worktrees::git(root, &["commit", "-m", "fixture"], None).await?;
    std::fs::write(root.join("code.txt"), "after\n中文\n")?;
    std::fs::write(root.join("new [literal].txt"), "new\n")?;
    let preview = ok(&app, "GET", "git/diff?path=code.txt", Value::Null).await?;
    assert!(preview["diff"].as_str().unwrap().contains("+after"));
    let comment = json!({"root":root,"path":"code.txt","staged":false,"digest":preview["digest"],"side":"new","line":1,"text":"review fixture"});
    let mut invalid = comment.clone();
    invalid["line"] = json!(999999);
    assert_eq!(api(&app, "POST", "git/comments", invalid).await?.0, 400);
    let comment = ok(&app, "POST", "git/comments", comment).await?;
    let fresh = ok(&app, "GET", "git/diff?path=code.txt", Value::Null).await?;
    assert_eq!(fresh["comments"][0]["stale"], false);
    std::fs::write(root.join("code.txt"), "external\n")?;
    assert_eq!(
        api(&app, "POST", "git/stage", preview.clone()).await?.0,
        400
    );
    let stale = ok(&app, "GET", "git/diff?path=code.txt", Value::Null).await?;
    assert_eq!(stale["comments"][0]["stale"], true);
    ok(&app, "POST", "git/stage", stale).await?;
    let staged = ok(
        &app,
        "GET",
        "git/diff?path=code.txt&staged=true",
        Value::Null,
    )
    .await?;
    assert!(staged["diff"].as_str().unwrap().contains("+external"));
    ok(&app, "POST", "git/stage", staged).await?;
    assert_eq!(
        std::fs::read_to_string(root.join("code.txt"))?,
        "external\n"
    );
    assert!(
        worktrees::git(root, &["diff", "--cached"], None)
            .await?
            .is_empty()
    );
    let new = ok(
        &app,
        "GET",
        "git/diff?path=new%20%5Bliteral%5D.txt",
        Value::Null,
    )
    .await?;
    assert!(new["diff"].as_str().unwrap().contains("+new"));
    ok(&app, "POST", "git/stage", new).await?;
    ok(
        &app,
        "DELETE",
        &format!("git/comments/{}", comment["id"].as_str().unwrap()),
        Value::Null,
    )
    .await?;
    assert!(app.store.entities("review_comment")?.is_empty());
    Ok(())
}
#[tokio::test]
async fn unborn_git_repositories_can_unstage_without_deleting_files() -> Result<()> {
    let (_t, app) = fixture()?;
    init_git(&app.default_workspace).await?;
    std::fs::write(app.default_workspace.join("new.txt"), "keep")?;
    let preview = ok(&app, "GET", "git/diff?path=new.txt", Value::Null).await?;
    ok(&app, "POST", "git/stage", preview).await?;
    let staged = ok(
        &app,
        "GET",
        "git/diff?path=new.txt&staged=true",
        Value::Null,
    )
    .await?;
    ok(&app, "POST", "git/stage", staged).await?;
    assert_eq!(
        std::fs::read_to_string(app.default_workspace.join("new.txt"))?,
        "keep"
    );
    Ok(())
}
#[tokio::test]
async fn panels_use_registered_worktree_and_reject_foreign_threads() -> Result<()> {
    let (_t, app) = fixture()?;
    init_git(&app.default_workspace).await?;
    std::fs::write(app.default_workspace.join("file"), "source")?;
    worktrees::git(&app.default_workspace, &["add", "file"], None).await?;
    worktrees::git(&app.default_workspace, &["commit", "-m", "base"], None).await?;
    let root = app.data.join("worktrees/tree");
    std::fs::create_dir_all(root.parent().unwrap())?;
    worktrees::git(
        &app.default_workspace,
        &["worktree", "add", "--detach", root.to_str().unwrap()],
        None,
    )
    .await?;
    app.store.put(
        "thread",
        "isolated",
        json!({"id":"isolated","workspace_id":"default","isolation":"worktree"}),
    )?;
    app.store.put(
        "worktree_binding",
        "default:isolated",
        json!({"root":root,"source":app.default_workspace,"status":"active"}),
    )?;
    let file = ok(
        &app,
        "GET",
        "files?path=file&thread_id=isolated",
        Value::Null,
    )
    .await?;
    assert_eq!(file["root"], json!(root));
    let body = json!({"root":root,"thread_id":"isolated","path":"file","version":file["version"],"content":"tree"});
    ok(&app, "PUT", "files", body).await?;
    assert_eq!(
        std::fs::read_to_string(app.default_workspace.join("file"))?,
        "source"
    );
    assert_eq!(std::fs::read_to_string(root.join("file"))?, "tree");
    let tree_search = ok(
        &app,
        "GET",
        "files/search?q=tree&kind=content&thread_id=isolated",
        Value::Null,
    )
    .await?;
    assert_eq!(tree_search["root"], json!(root));
    assert_eq!(tree_search["results"].as_array().unwrap().len(), 1);
    let primary_search = ok(&app, "GET", "files/search?q=tree&kind=content", Value::Null).await?;
    assert!(primary_search["results"].as_array().unwrap().is_empty());
    assert_eq!(
        api(&app, "GET", "files?thread_id=missing", Value::Null)
            .await?
            .0,
        404
    );
    Ok(())
}
#[cfg(unix)]
#[tokio::test]
async fn real_pty_supports_input_unicode_replay_resize_interrupt_exit_and_cleanup() -> Result<()> {
    let (_t, app) = fixture()?;
    let session = ok(
        &app,
        "POST",
        "terminals",
        json!({"root":app.default_workspace,"request_id":"session","rows":24,"cols":80}),
    )
    .await?;
    let duplicate = ok(
        &app,
        "POST",
        "terminals",
        json!({"root":app.default_workspace,"request_id":"session"}),
    )
    .await?;
    assert_eq!(session["id"], duplicate["id"]);
    let id = session["id"].as_str().unwrap();
    let input = json!({"root":session["root"],"input_id":"cmd1","data":STANDARD.encode("printf '终端唯一输出\\n'; stty size\n")});
    ok(
        &app,
        "POST",
        &format!("terminals/{id}/resize"),
        json!({"root":session["root"],"rows":30,"cols":100}),
    )
    .await?;
    ok(
        &app,
        "POST",
        &format!("terminals/{id}/input"),
        input.clone(),
    )
    .await?;
    let replay = ok(&app, "POST", &format!("terminals/{id}/input"), input).await?;
    assert_eq!(replay["duplicate"], true);
    let mut bytes = Vec::new();
    let mut seq = 0;
    for _ in 0..100 {
        let out = ok(
            &app,
            "GET",
            &format!("terminals/{id}?after={seq}"),
            Value::Null,
        )
        .await?;
        for chunk in out["chunks"].as_array().unwrap() {
            bytes.extend(STANDARD.decode(chunk["data"].as_str().unwrap())?);
            seq = chunk["seq"].as_u64().unwrap();
        }
        if String::from_utf8_lossy(&bytes).contains("30 100") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("终端唯一输出"));
    assert!(text.contains("30 100"), "{text}");
    let empty = ok(
        &app,
        "GET",
        &format!("terminals/{id}?after={seq}"),
        Value::Null,
    )
    .await?;
    assert!(empty["chunks"].as_array().unwrap().is_empty());
    for (key, data) in [
        ("sleep", "sleep 30\n"),
        ("interrupt", "\u{3}"),
        ("exit", "exit 7\n"),
    ] {
        ok(
            &app,
            "POST",
            &format!("terminals/{id}/input"),
            json!({"root":session["root"],"input_id":key,"data":STANDARD.encode(data)}),
        )
        .await?;
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
    let mut exited = false;
    for _ in 0..100 {
        let output = ok(&app, "GET", &format!("terminals/{id}"), Value::Null).await?;
        if output["finished"] == true {
            assert_eq!(output["exit_code"], 7);
            exited = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    assert!(exited);
    ok(&app, "DELETE", &format!("terminals/{id}"), Value::Null).await?;
    assert_eq!(
        api(&app, "GET", &format!("terminals/{id}"), Value::Null)
            .await?
            .0,
        404
    );
    let second = ok(
        &app,
        "POST",
        "terminals",
        json!({"root":app.default_workspace,"request_id":"cleanup"}),
    )
    .await?;
    app.terminals.shutdown().await;
    assert_eq!(
        api(
            &app,
            "GET",
            &format!("terminals/{}", second["id"].as_str().unwrap()),
            Value::Null
        )
        .await?
        .0,
        404
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn terminals_isolate_threads_bound_output_and_close_project_jobs() -> Result<()> {
    let (_t, app) = fixture()?;
    for id in ["one", "two"] {
        app.store
            .put("thread", id, json!({"id":id,"workspace_id":"default"}))?;
    }
    let session = ok(
        &app,
        "POST",
        "terminals",
        json!({"root":app.default_workspace,"thread_id":"one","request_id":"isolated"}),
    )
    .await?;
    let id = session["id"].as_str().unwrap();
    assert_eq!(
        api(
            &app,
            "GET",
            &format!("terminals/{id}?thread_id=two"),
            Value::Null
        )
        .await?
        .0,
        400
    );
    assert_eq!(
        api(
            &app,
            "DELETE",
            &format!("terminals/{id}?thread_id=two"),
            Value::Null
        )
        .await?
        .0,
        400
    );
    let data = "head -c 600000 /dev/zero | tr '\\0' x; printf '\\nBUFFER_DONE\\n'\n";
    ok(&app,"POST",&format!("terminals/{id}/input"),json!({"root":session["root"],"thread_id":"one","input_id":"flood","data":STANDARD.encode(data)})).await?;
    let mut done = false;
    for _ in 0..100 {
        let out = ok(
            &app,
            "GET",
            &format!("terminals/{id}?thread_id=one"),
            Value::Null,
        )
        .await?;
        let mut bytes = Vec::new();
        for chunk in out["chunks"].as_array().unwrap() {
            bytes.extend(STANDARD.decode(chunk["data"].as_str().unwrap())?);
        }
        if out["truncated"] == true && String::from_utf8_lossy(&bytes).contains("BUFFER_DONE") {
            assert!(bytes.len() <= 512000);
            done = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    assert!(done, "bounded output did not complete");
    app.terminals.close_project("default").await;
    let listed = ok(&app, "GET", "terminals?thread_id=one", Value::Null).await?;
    assert!(listed["terminals"].as_array().unwrap().is_empty());
    Ok(())
}

#[tokio::test]
async fn hunks_preserve_other_index_entries_and_reject_locks_stale_and_forged_patches() -> Result<()>
{
    let (_t, app) = fixture()?;
    let root = &app.default_workspace;
    init_git(root).await?;
    let before = (0..30).map(|i| format!("line {i}\n")).collect::<String>();
    std::fs::write(root.join("code.txt"), &before)?;
    std::fs::write(root.join("other.txt"), "old\n")?;
    worktrees::git(root, &["add", "."], None).await?;
    worktrees::git(root, &["commit", "-m", "base"], None).await?;
    let after = before
        .replace("line 1\n", "first change\n")
        .replace("line 25\n", "last change\n");
    std::fs::write(root.join("code.txt"), &after)?;
    std::fs::write(root.join("other.txt"), "already staged\n")?;
    worktrees::git(root, &["add", "other.txt"], None).await?;
    let preview = ok(&app, "GET", "git/diff?path=code.txt", Value::Null).await?;
    assert_eq!(preview["hunks"].as_array().unwrap().len(), 2);
    let mut body = preview.clone();
    body["hunk_id"] = preview["hunks"][0]["id"].clone();
    let lock = root.join(".git/index.lock");
    std::fs::write(&lock, "other Git lock")?;
    assert_eq!(api(&app, "POST", "git/hunk", body.clone()).await?.0, 400);
    assert_eq!(std::fs::read_to_string(&lock)?, "other Git lock");
    std::fs::remove_file(lock)?;
    let mut forged = body.clone();
    forged["hunk_id"] = json!("forged");
    forged["patch"] = json!("malicious");
    assert_eq!(api(&app, "POST", "git/hunk", forged).await?.0, 400);
    ok(&app, "POST", "git/hunk", body.clone()).await?;
    let indexed = worktrees::git(root, &["show", ":code.txt"], None).await?;
    assert_eq!(
        String::from_utf8(indexed)?,
        before.replace("line 1\n", "first change\n")
    );
    assert_eq!(std::fs::read_to_string(root.join("code.txt"))?, after);
    assert_eq!(
        String::from_utf8(worktrees::git(root, &["show", ":other.txt"], None).await?)?,
        "already staged\n"
    );
    assert_eq!(api(&app, "POST", "git/hunk", body).await?.0, 400);
    let staged = ok(
        &app,
        "GET",
        "git/diff?path=code.txt&staged=true",
        Value::Null,
    )
    .await?;
    let mut body = staged.clone();
    body["hunk_id"] = staged["hunks"][0]["id"].clone();
    ok(&app, "POST", "git/hunk", body).await?;
    assert_eq!(
        String::from_utf8(worktrees::git(root, &["show", ":code.txt"], None).await?)?,
        before
    );
    assert!(std::fs::read_dir(root.join(".git"))?.all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("workbench-index-")
    }));
    Ok(())
}
#[tokio::test]
async fn comparison_refs_are_resolved_and_comments_do_not_mix_with_worktree() -> Result<()> {
    let (_t, app) = fixture()?;
    let root = &app.default_workspace;
    init_git(root).await?;
    std::fs::write(root.join("file.txt"), "base\n")?;
    worktrees::git(root, &["add", "."], None).await?;
    worktrees::git(root, &["commit", "-m", "root"], None).await?;
    let original = String::from_utf8(worktrees::git(root, &["rev-parse", "HEAD"], None).await?)?
        .trim()
        .to_string();
    worktrees::git(root, &["branch", "baseline"], None).await?;
    std::fs::write(root.join("file.txt"), "committed\n")?;
    worktrees::git(root, &["commit", "-am", "change"], None).await?;
    std::fs::write(root.join("file.txt"), "uncommitted\n")?;
    let source = ok(
        &app,
        "POST",
        "git/sources",
        json!({"root":root,"kind":"branch","base_ref":"baseline","head_ref":"HEAD"}),
    )
    .await?;
    assert_eq!(source["base_sha"], original);
    let id = source["id"].as_str().unwrap();
    let diff = ok(
        &app,
        "GET",
        &format!("git/sources/{id}/diff?path=file.txt"),
        Value::Null,
    )
    .await?;
    assert!(diff["diff"].as_str().unwrap().contains("+committed"));
    assert!(!diff["diff"].as_str().unwrap().contains("uncommitted"));
    ok(&app,"POST","git/comments",json!({"root":root,"source_id":id,"path":"file.txt","digest":diff["digest"],"side":"new","line":1,"text":"branch review"})).await?;
    assert!(
        ok(&app, "GET", "git/diff?path=file.txt", Value::Null).await?["comments"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let commit = ok(
        &app,
        "POST",
        "git/sources",
        json!({"root":root,"kind":"commit","head_ref":original}),
    )
    .await?;
    assert_eq!(commit["files"][0]["path"], "file.txt");
    worktrees::git(root, &["commit", "-am", "advance"], None).await?;
    let changed = ok(
        &app,
        "GET",
        &format!("git/sources/{id}/diff?path=file.txt"),
        Value::Null,
    )
    .await?;
    assert_eq!(changed["comments"][0]["stale"], true);
    let fixed = ok(
        &app,
        "GET",
        &format!("git/sources/{}", commit["id"].as_str().unwrap()),
        Value::Null,
    )
    .await?;
    assert_eq!(fixed["head_sha"], original);
    app.store.put(
        "thread",
        "foreign",
        json!({"id":"foreign","workspace_id":"default"}),
    )?;
    assert_eq!(
        api(
            &app,
            "GET",
            &format!("git/sources/{id}?thread_id=foreign"),
            Value::Null
        )
        .await?
        .0,
        400
    );
    for invalid in ["--all", "missing-ref"] {
        assert_eq!(
            api(
                &app,
                "POST",
                "git/sources",
                json!({"root":root,"kind":"branch","base_ref":invalid})
            )
            .await?
            .0,
            400
        );
    }
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn agent_terminal_text_is_read_only_scoped_paginated_and_has_real_output() -> Result<()> {
    let (_t, app) = fixture()?;
    app.store.put(
        "thread",
        "owner",
        json!({"id":"owner","workspace_id":"default"}),
    )?;
    app.store.put(
        "thread",
        "other",
        json!({"id":"other","workspace_id":"default"}),
    )?;
    let scope = codex_workbench::workspace::Scope::resolve(&app, "default", "owner")?;
    let other = codex_workbench::workspace::Scope::resolve(&app, "default", "other")?;
    let session = ok(
        &app,
        "POST",
        "terminals",
        json!({"root":scope.root,"thread_id":"owner","request_id":"agent-output"}),
    )
    .await?;
    let id = session["id"].as_str().unwrap();
    ok(&app,"POST",&format!("terminals/{id}/input"),json!({"root":scope.root,"thread_id":"owner","input_id":"print","data":STANDARD.encode("printf '\\033[31m%s%s\\033[0m\\n' 'AGENT_' 'PTY_REAL'; head -c 70000 /dev/zero | tr '\\0' x; printf '\\nDONE\\n'\n")})).await?;
    let mut after = 0;
    let mut text = String::new();
    let mut done = false;
    for _ in 0..200 {
        let out = app
            .terminals
            .agent(
                &scope,
                "read_user_terminal",
                &json!({"terminal_id":id,"after":after,"max_bytes":8192}),
            )
            .await?;
        assert!(out["text"].as_str().unwrap().len() <= 8192);
        assert!(!out["text"].as_str().unwrap().contains('\u{1b}'));
        after = out["next_after"].as_u64().unwrap();
        text.push_str(out["text"].as_str().unwrap());
        if text.contains("AGENT_PTY_REAL") && text.contains("\nDONE\n") {
            done = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
    assert!(
        done,
        "actual PTY output missing: {}",
        &text[text.len().saturating_sub(300)..]
    );
    assert_eq!(
        app.terminals
            .agent(&scope, "list_user_terminals", &json!({}))
            .await?["terminals"][0]["id"],
        id
    );
    assert!(
        app.terminals
            .agent(&other, "read_user_terminal", &json!({"terminal_id":id}))
            .await
            .is_err()
    );
    assert!(
        app.terminals
            .agent(&other, "list_user_terminals", &json!({}))
            .await?["terminals"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let out = ok(
        &app,
        "GET",
        &format!("terminals/{id}/context?thread_id=owner"),
        Value::Null,
    )
    .await?;
    assert_eq!(out["untrusted"], true);
    app.terminals.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn worktree_hunk_uses_bound_index_and_preserves_missing_final_newline() -> Result<()> {
    let (_t, app) = fixture()?;
    let source = &app.default_workspace;
    init_git(source).await?;
    std::fs::write(source.join("code [literal].txt"), "old without newline")?;
    worktrees::git(source, &["add", "."], None).await?;
    worktrees::git(source, &["commit", "-m", "base"], None).await?;
    let root = app.data.join("worktrees/hunk");
    std::fs::create_dir_all(root.parent().unwrap())?;
    worktrees::git(
        source,
        &["worktree", "add", "--detach", root.to_str().unwrap()],
        None,
    )
    .await?;
    app.store.put(
        "thread",
        "hunk-tree",
        json!({"id":"hunk-tree","workspace_id":"default","isolation":"worktree"}),
    )?;
    app.store.put(
        "worktree_binding",
        "default:hunk-tree",
        json!({"root":root,"source":source,"status":"active"}),
    )?;
    std::fs::write(root.join("code [literal].txt"), "new without newline")?;
    let url = "git/diff?thread_id=hunk-tree&path=code%20%5Bliteral%5D.txt";
    let mut preview = ok(&app, "GET", url, Value::Null).await?;
    preview["thread_id"] = json!("hunk-tree");
    preview["hunk_id"] = preview["hunks"][0]["id"].clone();
    ok(&app, "POST", "git/hunk", preview).await?;
    assert_eq!(
        String::from_utf8(worktrees::git(&root, &["show", ":code [literal].txt"], None).await?)?,
        "new without newline"
    );
    assert!(
        worktrees::git(source, &["diff", "--cached"], None)
            .await?
            .is_empty()
    );
    assert_eq!(
        std::fs::read_to_string(source.join("code [literal].txt"))?,
        "old without newline"
    );
    let mut preview = ok(&app, "GET", &format!("{url}&staged=true"), Value::Null).await?;
    preview["thread_id"] = json!("hunk-tree");
    preview["hunk_id"] = preview["hunks"][0]["id"].clone();
    ok(&app, "POST", "git/hunk", preview).await?;
    assert!(
        worktrees::git(&root, &["diff", "--cached"], None)
            .await?
            .is_empty()
    );
    assert_eq!(
        std::fs::read_to_string(root.join("code [literal].txt"))?,
        "new without newline"
    );
    Ok(())
}

#[tokio::test]
async fn upload_payload_is_immutable_bounded_and_rejects_protected_or_foreign_paths() -> Result<()>
{
    let (temp, app) = fixture()?;
    let scope = codex_workbench::workspace::Scope::resolve(&app, "default", "")?;
    std::fs::write(scope.root.join("evidence.txt"), "ORIGINAL_UPLOAD")?;
    let payload =
        codex_workbench::browser_media::uploads(&app, &scope, &json!({"paths":["evidence.txt"]}))
            .await?;
    std::fs::write(scope.root.join("evidence.txt"), "LATER_EDIT")?;
    assert_eq!(
        STANDARD.decode(payload[0]["data"].as_str().unwrap())?,
        b"ORIGINAL_UPLOAD"
    );
    assert_eq!(payload[0]["size"], 15);
    std::fs::write(scope.root.join(".env"), "secret")?;
    std::fs::write(temp.path().join("outside"), "outside")?;
    std::fs::write(scope.root.join("large.bin"), vec![0; 10_000_001])?;
    for path in [".env", "../outside", ".git/config", "large.bin", "."] {
        assert!(
            codex_workbench::browser_media::uploads(&app, &scope, &json!({"paths":[path]}))
                .await
                .is_err(),
            "{path}"
        );
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("evidence.txt", scope.root.join("link"))?;
        assert!(
            codex_workbench::browser_media::uploads(&app, &scope, &json!({"paths":["link"]}))
                .await
                .is_err()
        );
    }
    Ok(())
}
