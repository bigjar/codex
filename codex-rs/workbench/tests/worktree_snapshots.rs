#![allow(clippy::unwrap_used)]
use anyhow::Result;
use codex_workbench::{Workbench, worktree_snapshots, worktrees};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

async fn commit(root: &Path, message: &str) -> Result<()> {
    worktrees::git(root, &["add", "-A", "--", "."], None).await?;
    worktrees::git(
        root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-m",
            message,
        ],
        None,
    )
    .await?;
    Ok(())
}
async fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>, Value)> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    std::fs::create_dir(&source)?;
    worktrees::git(&source, &["init"], None).await?;
    std::fs::write(source.join("base.txt"), "base")?;
    commit(&source, "base").await?;
    let app = Workbench::open(temp.path().join("data"), source.clone())?;
    let head = String::from_utf8(worktrees::git(&source, &["rev-parse", "HEAD"], None).await?)?;
    let binding = worktrees::create_binding(&app, &source, "default:thread", head.trim()).await?;
    app.store
        .put("worktree_binding", "default:thread", binding.clone())?;
    Ok((temp, app, binding))
}

#[tokio::test]
async fn committed_and_dirty_worktree_is_previewed_archived_and_restored_with_history() -> Result<()>
{
    let (_temp, app, binding) = fixture().await?;
    let root = Path::new(binding["root"].as_str().unwrap());
    std::fs::write(root.join("base.txt"), "committed")?;
    commit(root, "new commit").await?;
    let head = String::from_utf8(worktrees::git(root, &["rev-parse", "HEAD"], None).await?)?;
    std::fs::write(root.join("base.txt"), "dirty")?;
    std::fs::write(root.join("new.txt"), "new snapshot file")?;
    let index = worktrees::git(root, &["diff", "--cached"], None).await?;
    let p = worktrees::handle(app.clone(), "GET", &["default:thread"], json!({})).await?;
    assert_eq!(p["head"], head.trim());
    assert!(p["diff"].as_str().unwrap().contains("dirty"));
    assert_eq!(
        worktrees::git(root, &["diff", "--cached"], None).await?,
        index
    );
    let body =
        json!({"action":"archive","digest":p["recovery"]["digest"],"operation_id":"archive-1"});
    let archived =
        worktrees::handle(app.clone(), "POST", &["default:thread"], body.clone()).await?;
    assert_eq!(archived["status"], "archived");
    assert!(!root.exists());
    assert_eq!(
        worktrees::handle(app.clone(), "POST", &["default:thread"], body).await?,
        archived
    );
    let p = worktrees::handle(app.clone(), "GET", &["default:thread"], json!({})).await?;
    let restored = worktrees::handle(
        app.clone(),
        "POST",
        &["default:thread"],
        json!({"action":"restore","digest":p["digest"],"operation_id":"restore-1"}),
    )
    .await?;
    assert_eq!(restored["status"], "active");
    assert_eq!(std::fs::read_to_string(root.join("base.txt"))?, "dirty");
    assert_eq!(
        std::fs::read_to_string(root.join("new.txt"))?,
        "new snapshot file"
    );
    assert!(
        worktrees::git(
            root,
            &["merge-base", "--is-ancestor", head.trim(), "HEAD"],
            None
        )
        .await
        .is_ok()
    );
    assert!(
        worktrees::git(root, &["status", "--porcelain"], None)
            .await?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn changed_snapshot_and_ignored_files_never_remove_checkout() -> Result<()> {
    let (_temp, app, binding) = fixture().await?;
    let root = Path::new(binding["root"].as_str().unwrap());
    let p = worktree_snapshots::preview(&app, &binding).await?;
    std::fs::write(root.join("new.txt"), "after preview")?;
    assert!(
        worktrees::handle(
            app.clone(),
            "POST",
            &["default:thread"],
            json!({"action":"archive","digest":p["digest"],"operation_id":"stale"})
        )
        .await
        .is_err()
    );
    assert!(root.exists());
    std::fs::write(root.join(".gitignore"), "ignored.txt\n")?;
    std::fs::write(root.join("ignored.txt"), "preserve")?;
    let p = worktree_snapshots::preview(&app, &binding).await?;
    assert_eq!(p["can_archive"], false);
    assert!(
        worktrees::handle(
            app.clone(),
            "POST",
            &["default:thread"],
            json!({"action":"archive","digest":p["digest"],"operation_id":"ignored"})
        )
        .await
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(root.join("ignored.txt"))?,
        "preserve"
    );
    Ok(())
}

#[tokio::test]
async fn restore_refuses_existing_destination_and_changed_snapshot_ref() -> Result<()> {
    let (_temp, app, binding) = fixture().await?;
    let root = Path::new(binding["root"].as_str().unwrap());
    let p = worktree_snapshots::preview(&app, &binding).await?;
    let archived = worktrees::handle(
        app.clone(),
        "POST",
        &["default:thread"],
        json!({"action":"archive","digest":p["digest"],"operation_id":"archive"}),
    )
    .await?;
    let p = worktree_snapshots::preview(&app, &archived).await?;
    std::fs::create_dir(root)?;
    std::fs::write(root.join("external"), "do not replace")?;
    assert!(
        worktrees::handle(
            app.clone(),
            "POST",
            &["default:thread"],
            json!({"action":"restore","digest":p["digest"],"operation_id":"restore"})
        )
        .await
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(root.join("external"))?,
        "do not replace"
    );
    worktrees::git(
        &app.default_workspace,
        &[
            "update-ref",
            archived["snapshot"]["reference"].as_str().unwrap(),
            archived["snapshot"]["head"].as_str().unwrap(),
        ],
        None,
    )
    .await?;
    assert!(worktree_snapshots::preview(&app, &archived).await.is_err());
    Ok(())
}

#[tokio::test]
async fn handoff_preserves_staged_and_unstaged_changes_and_rejects_late_source_edits() -> Result<()>
{
    let (_temp, app, binding) = fixture().await?;
    let source = &app.default_workspace;
    let target = Path::new(binding["root"].as_str().unwrap());
    std::fs::write(source.join("base.txt"), "staged")?;
    worktrees::git(source, &["add", "base.txt"], None).await?;
    std::fs::write(source.join("base.txt"), "unstaged")?;
    std::fs::write(source.join("new.txt"), "new file")?;
    let snapshot = worktree_snapshots::transfer_snapshot(&app, source).await?;
    worktree_snapshots::apply_transfer(&app, target, &snapshot, false).await?;
    assert_eq!(
        std::fs::read_to_string(target.join("base.txt"))?,
        "unstaged"
    );
    assert_eq!(std::fs::read_to_string(target.join("new.txt"))?, "new file");
    assert_eq!(
        worktrees::git(source, &["diff", "--cached"], None).await?,
        worktrees::git(target, &["diff", "--cached"], None).await?
    );
    std::fs::write(source.join("base.txt"), "late external edit")?;
    assert!(
        worktree_snapshots::apply_transfer(&app, source, &snapshot, true)
            .await
            .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(source.join("base.txt"))?,
        "late external edit"
    );
    std::fs::write(source.join("base.txt"), "unstaged")?;
    worktree_snapshots::apply_transfer(&app, source, &snapshot, true).await?;
    assert_eq!(std::fs::read_to_string(source.join("base.txt"))?, "base");
    assert!(!source.join("new.txt").exists());
    assert!(
        worktrees::git(source, &["status", "--porcelain"], None)
            .await?
            .is_empty()
    );
    assert_eq!(std::fs::read_to_string(target.join("new.txt"))?, "new file");
    Ok(())
}

#[tokio::test]
async fn snapshot_and_diff_never_execute_named_filters_or_textconv() -> Result<()> {
    let (_temp, app, binding) = fixture().await?;
    let root = Path::new(binding["root"].as_str().unwrap());
    let marker = app.data.join("filter-was-executed");
    let program = format!("touch {}; cat", marker.display());
    worktrees::git(root, &["config", "filter.x=y.clean", &program], None).await?;
    worktrees::git(root, &["config", "filter.x=y.required", "true"], None).await?;
    worktrees::git(root, &["config", "diff.fixture.textconv", &program], None).await?;
    std::fs::write(
        root.join(".gitattributes"),
        "base.txt filter=x=y diff=fixture\n",
    )?;
    std::fs::write(root.join("base.txt"), "changed snapshot")?;
    let snapshot = worktree_snapshots::transfer_snapshot(&app, root).await?;
    assert!(!snapshot["unstaged_patch"].as_str().unwrap().is_empty());
    assert!(
        !marker.exists(),
        "a review must never execute configured conversion commands"
    );
    Ok(())
}
