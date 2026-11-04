#![allow(clippy::unwrap_used)]
use anyhow::Result;
use codex_workbench::{Workbench, git_delivery, workspace::Scope, worktrees};
use serde_json::{Value, json};
async fn execute(app: &Workbench, scope: &Scope, request: Value, id: &str) -> Result<Value> {
    let p = git_delivery::handle(app, scope, "POST", &["preview"], &request).await?;
    let mut body = request;
    body["digest"] = p["digest"].clone();
    body["reviewed"] = json!(true);
    body["operation_id"] = json!(id);
    git_delivery::handle(app, scope, "POST", &[], &body).await
}
#[tokio::test]
async fn commit_branch_and_push_use_reviewed_state_without_staging_other_files() -> Result<()> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("source");
    std::fs::create_dir(&root)?;
    let root = root.canonicalize()?;
    for args in [
        &["init"][..],
        &["config", "user.name", "Fixture"],
        &["config", "user.email", "fixture@example.invalid"],
    ] {
        worktrees::git(&root, args, None).await?;
    }
    std::fs::write(root.join("base"), "base")?;
    worktrees::git(&root, &["add", "base"], None).await?;
    worktrees::git(&root, &["commit", "-m", "base"], None).await?;
    let remote = t.path().join("remote.git");
    std::fs::create_dir(&remote)?;
    worktrees::git(&remote, &["init", "--bare"], None).await?;
    worktrees::git(
        &root,
        &["remote", "add", "origin", remote.to_str().unwrap()],
        None,
    )
    .await?;
    let app = Workbench::open(t.path().join("data"), root.clone())?;
    let scope = Scope::resolve(&app, "default", "")?;
    assert_eq!(
        execute(
            &app,
            &scope,
            json!({"root":root,"action":"branch","branch":"codex/delivery"}),
            "branch"
        )
        .await?["status"],
        "completed"
    );
    std::fs::write(root.join("base"), "staged")?;
    worktrees::git(&root, &["add", "base"], None).await?;
    std::fs::write(root.join("untracked"), "do not stage")?;
    let req = json!({"root":root,"action":"commit","message":"reviewed commit"});
    let p = git_delivery::handle(&app, &scope, "POST", &["preview"], &req).await?;
    std::fs::write(root.join("base"), "changed index")?;
    worktrees::git(&root, &["add", "base"], None).await?;
    let mut stale = req.clone();
    stale["digest"] = p["digest"].clone();
    stale["reviewed"] = json!(true);
    stale["operation_id"] = json!("stale");
    assert!(
        git_delivery::handle(&app, &scope, "POST", &[], &stale)
            .await
            .is_err()
    );
    let r = execute(&app, &scope, req, "commit").await?;
    assert_eq!(r["status"], "completed");
    assert!(
        worktrees::git(&root, &["ls-files", "--error-unmatch", "untracked"], None)
            .await
            .is_err()
    );
    let pushed = execute(
        &app,
        &scope,
        json!({"root":root,"action":"push","branch":"codex/delivery","remote":"origin"}),
        "push",
    )
    .await?;
    assert_eq!(pushed["status"], "completed");
    assert_eq!(
        worktrees::git(&remote, &["rev-parse", "refs/heads/codex/delivery"], None).await?,
        worktrees::git(&root, &["rev-parse", "HEAD"], None).await?
    );
    // A second project rooted below the same checkout must not bypass an unknown receipt.
    let nested = root.join("nested");
    std::fs::create_dir(&nested)?;
    app.store.put(
        "project",
        "nested",
        json!({"id":"nested","path":nested,"closed":false}),
    )?;
    let child_scope = Scope::resolve(&app, "nested", "")?;
    app.store.put(
        "git_operation",
        "uncertain",
        json!({"id":"uncertain","root":root,"checkout_root":root,"status":"unknown"}),
    )?;
    assert!(
        git_delivery::handle(
            &app,
            &child_scope,
            "POST",
            &["preview"],
            &json!({"root":nested,"action":"branch","branch":"codex/escape"})
        )
        .await
        .is_err()
    );
    app.store.delete("git_operation", "uncertain")?;
    // Default commits cannot execute an arbitrary repository signing program.
    let marker = app.data.join("gpg-executed");
    let program = app.data.join("fake-gpg");
    std::fs::write(
        &program,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700))?;
    }
    worktrees::git(
        &root,
        &["config", "gpg.program", program.to_str().unwrap()],
        None,
    )
    .await?;
    worktrees::git(&root, &["config", "commit.gpgsign", "true"], None).await?;
    std::fs::write(root.join("base"), "unsigned staged")?;
    worktrees::git(&root, &["add", "base"], None).await?;
    assert_eq!(
        execute(
            &app,
            &scope,
            json!({"root":root,"action":"commit","message":"explicit unsigned"}),
            "unsigned"
        )
        .await?["status"],
        "completed"
    );
    assert!(!marker.exists());
    worktrees::git(
        &root,
        &[
            "remote",
            "set-url",
            "--add",
            "--push",
            "origin",
            remote.to_str().unwrap(),
        ],
        None,
    )
    .await?;
    worktrees::git(
        &root,
        &[
            "remote",
            "set-url",
            "--add",
            "--push",
            "origin",
            "https://second.invalid/repo",
        ],
        None,
    )
    .await?;
    assert!(
        git_delivery::handle(
            &app,
            &scope,
            "POST",
            &["preview"],
            &json!({"root":root,"action":"push","branch":"codex/delivery","remote":"origin"})
        )
        .await
        .is_err()
    );
    Ok(())
}
