#![allow(clippy::unwrap_used)]
use anyhow::Result;
use codex_workbench::{Workbench, external_editor, workspace::Scope};
use serde_json::json;
use std::{collections::HashMap, sync::Arc};

fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    Ok((
        temp,
        Workbench::open(root.parent().unwrap().join("data"), root)?,
    ))
}
fn query(app: &Workbench, scope: &Scope, path: &str) -> Result<HashMap<String, String>> {
    Ok(HashMap::from([
        ("path".into(), path.into()),
        ("expected_root".into(), scope.root.to_str().unwrap().into()),
        (
            "expected_project_fingerprint".into(),
            codex_workbench::workspace::project_roots::fingerprint(
                app,
                &scope.project,
                &scope.root,
            )?,
        ),
    ]))
}
#[test]
fn editor_targets_are_real_scoped_paths_without_loading_large_binary_contents() -> Result<()> {
    let (temp, app) = fixture()?;
    std::fs::write(app.default_workspace.join("large.bin"), vec![0; 1_100_000])?;
    let scope = Scope::resolve(&app, "default", "")?;
    let mut reviewed = query(&app, &scope, "large.bin")?;
    reviewed.insert("line".into(), "29".into());
    reviewed.insert("column".into(), "4".into());
    let target = external_editor::target(&app, &scope, &reviewed)?;
    assert_eq!(target["project_id"], "default");
    assert_eq!(
        target["path"],
        json!(app.default_workspace.join("large.bin").canonicalize()?)
    );
    assert_eq!(target["location"], json!({"line":29,"column":4}));
    assert_eq!(target["directory"], false);
    assert!(target.get("content").is_none());
    for path in ["../outside", ".env", app.data.to_str().unwrap()] {
        assert!(external_editor::target(&app, &scope, &query(&app, &scope, path)?).is_err());
    }
    #[cfg(unix)]
    {
        let outside = temp.path().join("outside");
        std::fs::write(&outside, "not authorized")?;
        std::os::unix::fs::symlink(&outside, app.default_workspace.join("escape"))?;
        assert!(external_editor::target(&app, &scope, &query(&app, &scope, "escape")?).is_err());
        assert!(target["identity"]["inode"].as_str().is_some());
    }
    Ok(())
}
#[test]
fn editor_target_directory_identity_and_coordinates_are_checked() -> Result<()> {
    let (_temp, app) = fixture()?;
    let scope = Scope::resolve(&app, "default", "")?;
    let target = external_editor::target(&app, &scope, &query(&app, &scope, ".")?)?;
    assert_eq!(target["directory"], true);
    for value in ["0", "10000001", "1;touch x", "-1"] {
        let mut reviewed = query(&app, &scope, ".")?;
        reviewed.insert("line".into(), value.into());
        assert!(external_editor::target(&app, &scope, &reviewed).is_err());
    }
    app.store.put(
        "thread",
        "archived-editor",
        json!({"id":"archived-editor","workspace_id":"default","archived":true}),
    )?;
    assert!(Scope::resolve(&app, "default", "archived-editor").is_err());
    let mut project = app.store.entity("project", "default")?.unwrap();
    project["closed"] = json!(true);
    app.store.put("project", "default", project)?;
    assert!(Scope::resolve(&app, "default", "").is_err());
    Ok(())
}

#[test]
fn reviewed_editor_scope_refuses_root_or_grant_identity_replacement() -> Result<()> {
    let (temp, app) = fixture()?;
    let scope = Scope::resolve(&app, "default", "")?;
    std::fs::write(scope.root.join("note.txt"), "old")?;
    let reviewed = query(&app, &scope, "note.txt")?;
    assert!(external_editor::target(&app, &scope, &HashMap::new()).is_err());
    let mut wrong = reviewed.clone();
    wrong.insert("expected_root".into(), temp.path().to_string_lossy().into());
    assert!(external_editor::target(&app, &scope, &wrong).is_err());
    std::fs::rename(&scope.root, temp.path().join("old-root"))?;
    std::fs::create_dir(&scope.root)?;
    std::fs::write(scope.root.join("note.txt"), "replacement")?;
    let current = Scope::resolve(&app, "default", "")?;
    assert!(external_editor::target(&app, &current, &reviewed).is_err());
    assert!(external_editor::target(&app, &current, &query(&app, &current, "note.txt")?).is_ok());
    Ok(())
}
