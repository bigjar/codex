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
async fn changes_surface_generated_attributes_are_exact_batched_and_hide_protected_paths()
-> Result<()> {
    let (_temp, app) = fixture()?;
    let root = &app.default_workspace;
    init_git(root).await?;
    let attributes = "set.txt linguist-generated\ntrue.txt linguist-generated=true\nunset.txt -linguist-generated\nfalse.txt linguist-generated=false\nupper.txt linguist-generated=TRUE\nvalue.txt linguist-generated=generated\nempty.txt linguist-generated=\n.env linguist-generated\n-literal.txt linguist-generated\n\"odd\\tline\\n.txt\" linguist-generated=true\n";
    std::fs::write(root.join(".gitattributes"), attributes)?;
    let names = [
        "set.txt",
        "true.txt",
        "unset.txt",
        "false.txt",
        "upper.txt",
        "value.txt",
        "empty.txt",
        "plain.txt",
        ".env",
        "-literal.txt",
        "odd\tline\n.txt",
    ];
    for name in names {
        std::fs::write(root.join(name), "before\n")?;
    }
    worktrees::git(root, &["add", "."], None).await?;
    worktrees::git(root, &["commit", "-m", "attribute base"], None).await?;
    worktrees::git(root, &["branch", "attribute-base"], None).await?;
    for name in names {
        std::fs::write(root.join(name), "after\n")?;
    }
    let status = ok(&app, "GET", "git/review-status", Value::Null).await?;
    assert_eq!(status["generated_available"], true);
    assert_eq!(status["hidden"], 1);
    for file in status["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        assert_ne!(path, ".env");
        assert_eq!(
            file["generated"],
            json!(matches!(
                path,
                "set.txt" | "true.txt" | "-literal.txt" | "odd\tline\n.txt"
            )),
            "{path}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(root.join(".gitattributes"))?,
        attributes
    );
    worktrees::git(root, &["commit", "-am", "attribute changes"], None).await?;
    let source = ok(
        &app,
        "POST",
        "git/sources",
        json!({"root":root,"kind":"branch","base_ref":"attribute-base","head_ref":"HEAD"}),
    )
    .await?;
    assert_eq!(source["generated_available"], true);
    assert_eq!(source["hidden"], 1);
    assert_eq!(
        source["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["generated"] == true)
            .count(),
        4
    );
    let preview = ok(
        &app,
        "GET",
        &format!(
            "git/sources/{}/diff?path=set.txt",
            source["id"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await?;
    assert_eq!(
        preview["source"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == "set.txt")
            .unwrap()["generated"],
        true
    );
    std::fs::write(root.join(".gitattributes"), ".env linguist-generated\n")?;
    std::fs::write(root.join("plain.txt"), "visible\n")?;
    std::fs::write(root.join(".env"), "hidden\n")?;
    let status = ok(&app, "GET", "git/review-status", Value::Null).await?;
    assert_eq!(status["generated_available"], false);
    assert!(
        status["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["generated"] == false)
    );
    Ok(())
}

#[tokio::test]
async fn changes_surface_media_sides_use_magic_scoped_bytes_and_never_expose_html_or_svg()
-> Result<()> {
    let (_temp, app) = fixture()?;
    let root = &app.default_workspace;
    init_git(root).await?;
    let png=STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/2ZkAAAAASUVORK5CYII=")?;
    std::fs::write(root.join("picture.bin"), &png)?;
    worktrees::git(root, &["add", "picture.bin"], None).await?;
    worktrees::git(root, &["commit", "-m", "media base"], None).await?;
    let jpeg = b"\xff\xd8\xff\xe0\x00\x10JPEG magic fixture";
    std::fs::write(root.join("picture.bin"), jpeg)?;
    let old = ok(
        &app,
        "GET",
        "git/review-file?path=picture.bin&side=old",
        Value::Null,
    )
    .await?;
    let new = ok(
        &app,
        "GET",
        "git/review-file?path=picture.bin&side=new",
        Value::Null,
    )
    .await?;
    assert_eq!(old["content_type"], "image/png");
    assert_eq!(new["content_type"], "image/jpeg");
    assert_eq!(
        old["data_url"],
        format!("data:image/png;base64,{}", STANDARD.encode(&png))
    );
    assert_eq!(
        new["data_url"],
        format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg))
    );
    assert_eq!(old["digest"], new["digest"]);
    for (name, bytes, mime) in [
        ("gif.bin", b"GIF89a fixture".as_slice(), Some("image/gif")),
        (
            "webp.bin",
            b"RIFF\x04\0\0\0WEBP".as_slice(),
            Some("image/webp"),
        ),
        (
            "pdf.bin",
            b"%PDF-1.7\nfixture\n%%EOF".as_slice(),
            Some("application/pdf"),
        ),
        (
            "fake.png",
            b"<svg xmlns='http://www.w3.org/2000/svg'></svg>".as_slice(),
            None,
        ),
        (
            "fake.pdf",
            b"<html><script>fixture</script></html>".as_slice(),
            None,
        ),
        ("plain.bin", b"\0not a media image".as_slice(), None),
    ] {
        std::fs::write(root.join(name), bytes)?;
        let file = ok(
            &app,
            "GET",
            &format!("git/review-file?path={name}&side=new"),
            Value::Null,
        )
        .await?;
        assert_eq!(file["content_type"], json!(mime), "{name}");
        assert_eq!(file["data_url"].is_string(), mime.is_some(), "{name}");
    }
    std::fs::write(root.join(".env.png"), &png)?;
    assert_ne!(
        api(
            &app,
            "GET",
            "git/review-file?path=.env.png&side=new",
            Value::Null
        )
        .await?
        .0,
        200
    );
    let mut large = png;
    large.resize(1_000_001, 0);
    std::fs::write(root.join("large.png"), large)?;
    assert_ne!(
        api(
            &app,
            "GET",
            "git/review-file?path=large.png&side=new",
            Value::Null
        )
        .await?
        .0,
        200
    );
    Ok(())
}

#[tokio::test]
async fn changes_surface_working_branch_compares_merge_base_to_disk_without_changing_legacy_sources()
-> Result<()> {
    let (_temp, app) = fixture()?;
    let root = &app.default_workspace;
    init_git(root).await?;
    for name in ["code.txt", "deleted.txt", "swap.txt"] {
        std::fs::write(root.join(name), "before\n")?;
    }
    std::fs::write(root.join(".gitattributes"), "gen* linguist-generated\n")?;
    worktrees::git(root, &["add", "."], None).await?;
    worktrees::git(root, &["commit", "-m", "branch base"], None).await?;
    worktrees::git(root, &["branch", "baseline"], None).await?;
    std::fs::write(root.join("code.txt"), "indexed\n")?;
    worktrees::git(root, &["add", "code.txt"], None).await?;
    std::fs::write(root.join("code.txt"), "working\n")?;
    std::fs::remove_file(root.join("deleted.txt"))?;
    std::fs::write(root.join("gen-new.txt"), "generated\n")?;
    std::fs::write(root.join("new.txt"), "new without newline")?;
    worktrees::git(root, &["rm", "--cached", "swap.txt"], None).await?;
    std::fs::write(root.join("swap.txt"), "recreated\n")?;
    let index = std::fs::read(root.join(".git/index"))?;
    let fixed = ok(
        &app,
        "POST",
        "git/sources",
        json!({"root":root,"kind":"branch","base_ref":"baseline","head_ref":"HEAD"}),
    )
    .await?;
    assert_eq!(fixed["files"], json!([]));
    assert_eq!(fixed["working_tree"], false);
    let working=ok(&app,"POST","git/sources",json!({"root":root,"kind":"branch","base_ref":"baseline","head_ref":"HEAD","working_tree":true})).await?;
    assert_eq!(working["working_tree"], true);
    assert_eq!(working["base_sha"], working["head_sha"]);
    assert_eq!(working["files"].as_array().unwrap().len(), 5);
    assert_eq!(working["generated_available"], true);
    assert_eq!(working["additions"], 4);
    assert_eq!(working["deletions"], 3);
    let id = working["id"].as_str().unwrap();
    let code = ok(
        &app,
        "GET",
        &format!("git/sources/{id}/diff?path=code.txt"),
        Value::Null,
    )
    .await?;
    assert!(code["diff"].as_str().unwrap().contains("-before\n+working"));
    assert!(!code["diff"].as_str().unwrap().contains("indexed"));
    let old = ok(
        &app,
        "GET",
        &format!("git/review-file?source_id={id}&path=code.txt&side=old"),
        Value::Null,
    )
    .await?;
    let new = ok(
        &app,
        "GET",
        &format!("git/review-file?source_id={id}&path=code.txt&side=new"),
        Value::Null,
    )
    .await?;
    assert_eq!(old["content"], "before\n");
    assert_eq!(new["content"], "working\n");
    assert_eq!(old["digest"], code["digest"]);
    assert_eq!(new["digest"], code["digest"]);
    let untracked = ok(
        &app,
        "GET",
        &format!("git/sources/{id}/diff?path=new.txt"),
        Value::Null,
    )
    .await?;
    assert!(
        untracked["diff"]
            .as_str()
            .unwrap()
            .contains("+new without newline\n\\ No newline at end of file")
    );
    let untracked_old = ok(
        &app,
        "GET",
        &format!("git/review-file?source_id={id}&path=new.txt&side=old"),
        Value::Null,
    )
    .await?;
    assert_eq!(untracked_old["content"], "");
    let swap = ok(
        &app,
        "GET",
        &format!("git/sources/{id}/diff?path=swap.txt"),
        Value::Null,
    )
    .await?;
    assert!(
        swap["diff"]
            .as_str()
            .unwrap()
            .contains("-before\n+recreated")
    );
    let deleted = ok(
        &app,
        "GET",
        &format!("git/review-file?source_id={id}&path=deleted.txt&side=new"),
        Value::Null,
    )
    .await?;
    assert_eq!(deleted["content"], "");
    ok(&app,"POST","git/comments",json!({"root":root,"path":"code.txt","source_id":id,"digest":code["digest"],"line":1,"side":"new","text":"working comment"})).await?;
    std::fs::write(root.join("code.txt"), "updated\n")?;
    let next = ok(
        &app,
        "GET",
        &format!("git/sources/{id}/diff?path=code.txt"),
        Value::Null,
    )
    .await?;
    assert_ne!(next["digest"], code["digest"]);
    assert_eq!(next["comments"][0]["stale"], true);
    let fixed = ok(
        &app,
        "GET",
        &format!("git/sources/{}", fixed["id"].as_str().unwrap()),
        Value::Null,
    )
    .await?;
    assert_eq!(fixed["files"], json!([]));
    assert_eq!(std::fs::read(root.join(".git/index"))?, index);
    Ok(())
}

#[tokio::test]
async fn changes_surface_default_branch_uses_only_existing_remote_refs_without_network()
-> Result<()> {
    let (_temp, app) = fixture()?;
    let root = &app.default_workspace;
    init_git(root).await?;
    std::fs::write(root.join("a"), "base\n")?;
    worktrees::git(root, &["add", "a"], None).await?;
    worktrees::git(root, &["commit", "-m", "base"], None).await?;
    worktrees::git(root, &["branch", "main"], None).await?;
    assert!(ok(&app, "GET", "git/refs", Value::Null).await?["default_branch"].is_null());
    worktrees::git(
        root,
        &[
            "remote",
            "add",
            "origin",
            "https://example.invalid/fixture-only",
        ],
        None,
    )
    .await?;
    assert!(ok(&app, "GET", "git/refs", Value::Null).await?["default_branch"].is_null());
    worktrees::git(
        root,
        &["update-ref", "refs/remotes/origin/master", "HEAD"],
        None,
    )
    .await?;
    assert_eq!(
        ok(&app, "GET", "git/refs", Value::Null).await?["default_branch"],
        "origin/master"
    );
    worktrees::git(
        root,
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
        None,
    )
    .await?;
    assert_eq!(
        ok(&app, "GET", "git/refs", Value::Null).await?["default_branch"],
        "origin/main"
    );
    worktrees::git(
        root,
        &["update-ref", "refs/remotes/origin/develop", "HEAD"],
        None,
    )
    .await?;
    worktrees::git(
        root,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/develop",
        ],
        None,
    )
    .await?;
    assert_eq!(
        ok(&app, "GET", "git/refs", Value::Null).await?["default_branch"],
        "origin/develop"
    );
    Ok(())
}

#[tokio::test]
async fn changes_surface_repository_selection_and_non_git_states_are_scoped() -> Result<()> {
    let (temp, app) = fixture()?;
    let root = &app.default_workspace;
    let state = ok(&app, "GET", "git/review-status", Value::Null).await?;
    assert_eq!(state["repository"], false);
    assert_eq!(state["reason"], "not-git-repository");
    assert!(!root.join(".git").exists());
    assert_ne!(
        api(&app, "POST", "git/init", json!({"root":root})).await?.0,
        200
    );
    ok(
        &app,
        "POST",
        "git/init",
        json!({"root":root,"reviewed":true}),
    )
    .await?;
    let second = temp.path().join("second");
    std::fs::create_dir(&second)?;
    let second = second.canonicalize()?;
    init_git(&second).await?;
    let foreign = temp.path().join("foreign");
    std::fs::create_dir(&foreign)?;
    let foreign = foreign.canonicalize()?;
    init_git(&foreign).await?;
    let mut project = app.store.entity("project", "default")?.unwrap();
    project["folders"] = json!([{"id":"primary","path":root},{"id":"secondary","path":second}]);
    app.store.put("project", "default", project)?;
    let selection = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("repository_root", second.to_str().unwrap())
        .finish();
    let selected = ok(
        &app,
        "GET",
        &format!("git/review-status?{selection}"),
        Value::Null,
    )
    .await?;
    assert_eq!(selected["root"], second.to_string_lossy().as_ref());
    let repos = ok(
        &app,
        "GET",
        &format!("git/repositories?{selection}"),
        Value::Null,
    )
    .await?;
    assert_eq!(repos["repositories"].as_array().unwrap().len(), 2);
    let selection = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("repository_root", foreign.to_str().unwrap())
        .finish();
    assert_ne!(
        api(
            &app,
            "GET",
            &format!("git/review-status?{selection}"),
            Value::Null
        )
        .await?
        .0,
        200
    );
    let child = root.join("child");
    std::fs::create_dir(&child)?;
    let nested = Workbench::open(temp.path().join("nested-data"), child.clone())?;
    let state = ok(&nested, "GET", "git/review-status", Value::Null).await?;
    assert_eq!(state["reason"], "repository-root-outside-scope");
    assert_ne!(
        api(
            &nested,
            "POST",
            "git/init",
            json!({"root":child,"reviewed":true})
        )
        .await?
        .0,
        200
    );
    assert!(!child.join(".git").exists());
    Ok(())
}

#[tokio::test]
async fn changes_surface_counts_full_sides_and_combined_diff_preserve_git_identity() -> Result<()> {
    let (_temp, app) = fixture()?;
    let root = &app.default_workspace;
    init_git(root).await?;
    let base = (0..30).map(|n| format!("line {n}\n")).collect::<String>();
    std::fs::write(root.join("code.txt"), &base)?;
    worktrees::git(root, &["add", "code.txt"], None).await?;
    worktrees::git(root, &["commit", "-m", "base"], None).await?;
    worktrees::git(root, &["branch", "baseline"], None).await?;
    let indexed = base.replace("line 1\n", "index one\n");
    std::fs::write(root.join("code.txt"), &indexed)?;
    worktrees::git(root, &["add", "code.txt"], None).await?;
    let current = indexed.replace("line 25\n", "working last\n");
    std::fs::write(root.join("code.txt"), &current)?;
    std::fs::write(root.join("new\tline\n.txt"), "new\nlast")?;
    std::fs::write(root.join("binary"), [0, 1, 2])?;
    std::fs::write(root.join(".env"), "protected\n")?;
    let status = ok(&app, "GET", "git/review-status", Value::Null).await?;
    assert_eq!(status["additions"], 4);
    assert_eq!(status["deletions"], 2);
    let code = status["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "code.txt")
        .unwrap();
    assert_eq!(code["index_additions"], 1);
    assert_eq!(code["index_deletions"], 1);
    assert_eq!(code["worktree_additions"], 1);
    assert_eq!(code["worktree_deletions"], 1);
    assert!(
        status["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["path"] != ".env")
    );
    let binary = status["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "binary")
        .unwrap();
    assert_eq!(binary["binary"], true);
    assert!(binary["additions"].is_null());
    let unstaged_old = ok(
        &app,
        "GET",
        "git/review-file?path=code.txt&side=old",
        Value::Null,
    )
    .await?;
    assert_eq!(unstaged_old["content"], indexed);
    let staged_old = ok(
        &app,
        "GET",
        "git/review-file?path=code.txt&side=old&staged=true",
        Value::Null,
    )
    .await?;
    assert_eq!(staged_old["content"], base);
    let staged_new = ok(
        &app,
        "GET",
        "git/review-file?path=code.txt&side=new&staged=true",
        Value::Null,
    )
    .await?;
    assert_eq!(staged_new["content"], indexed);
    let combined = ok(
        &app,
        "GET",
        "git/review-diff?path=code.txt&mode=uncommitted",
        Value::Null,
    )
    .await?;
    assert!(combined["diff"].as_str().unwrap().contains("+index one"));
    assert!(combined["diff"].as_str().unwrap().contains("+working last"));
    assert_eq!(combined["hunks"], json!([]));
    assert_eq!(combined["comments"], json!([]));
    let combined_old = ok(
        &app,
        "GET",
        "git/review-file?path=code.txt&side=old&mode=uncommitted",
        Value::Null,
    )
    .await?;
    assert_eq!(combined_old["content"], base);
    assert_eq!(combined_old["digest"], combined["digest"]);
    assert_ne!(
        api(
            &app,
            "GET",
            "git/review-file?path=.env&side=new",
            Value::Null
        )
        .await?
        .0,
        200
    );
    assert_ne!(
        api(
            &app,
            "GET",
            "git/review-file?path=code.txt&side=new&digest=stale",
            Value::Null
        )
        .await?
        .0,
        200
    );
    worktrees::git(root, &["commit", "-m", "index change"], None).await?;
    let source = ok(
        &app,
        "POST",
        "git/sources",
        json!({"root":root,"kind":"branch","base_ref":"baseline","head_ref":"HEAD"}),
    )
    .await?;
    assert_eq!(source["files"][0]["additions"], 1);
    assert_eq!(source["files"][0]["deletions"], 1);
    assert_eq!(source["files"][0]["change_kind"], "M");
    let source_old = ok(
        &app,
        "GET",
        &format!(
            "git/review-file?path=code.txt&side=old&source_id={}",
            source["id"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await?;
    let source_new = ok(
        &app,
        "GET",
        &format!(
            "git/review-file?path=code.txt&side=new&source_id={}",
            source["id"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await?;
    assert_eq!(source_old["content"], base);
    assert_eq!(source_new["content"], indexed);
    assert_eq!(std::fs::read_to_string(root.join("code.txt"))?, current);
    Ok(())
}

#[tokio::test]
async fn changes_surface_revert_is_digest_bound_index_preserving_and_confirms_deletion()
-> Result<()> {
    let (_temp, app) = fixture()?;
    let root = &app.default_workspace;
    init_git(root).await?;
    let base = (0..35).map(|n| format!("line {n}\n")).collect::<String>();
    std::fs::write(root.join("code.txt"), &base)?;
    std::fs::write(root.join("binary"), [0, 1, 2])?;
    std::fs::write(root.join("deleted"), "restore me\n")?;
    std::fs::write(root.join("eof"), "before")?;
    #[cfg(unix)]
    std::os::unix::fs::symlink("code.txt", root.join("link"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(root.join("deleted"), std::fs::Permissions::from_mode(0o755))?;
    }
    worktrees::git(root, &["add", "."], None).await?;
    worktrees::git(root, &["commit", "-m", "base"], None).await?;
    let indexed = base.replace("line 0\n", "indexed\n");
    std::fs::write(root.join("code.txt"), &indexed)?;
    worktrees::git(root, &["add", "code.txt"], None).await?;
    let current = indexed
        .replace("line 3\n", "working first\n")
        .replace("line 28\n", "working last\n");
    std::fs::write(root.join("code.txt"), &current)?;
    let index = std::fs::read(root.join(".git/index"))?;
    let preview = ok(&app, "GET", "git/diff?path=code.txt", Value::Null).await?;
    let mut request =
        json!({"root":root,"path":"code.txt","digest":preview["digest"],"hunk_id":"forged"});
    assert_ne!(
        api(&app, "POST", "git/revert", request.clone()).await?.0,
        200
    );
    request["hunk_id"] = json!(42);
    assert_ne!(
        api(&app, "POST", "git/revert", request.clone()).await?.0,
        200
    );
    assert_eq!(std::fs::read_to_string(root.join("code.txt"))?, current);
    request["hunk_id"] = preview["hunks"][0]["id"].clone();
    std::fs::write(root.join(".git/index.lock"), "foreign lock")?;
    assert_ne!(
        api(&app, "POST", "git/revert", request.clone()).await?.0,
        200
    );
    assert_eq!(
        std::fs::read_to_string(root.join(".git/index.lock"))?,
        "foreign lock"
    );
    std::fs::remove_file(root.join(".git/index.lock"))?;
    ok(&app, "POST", "git/revert", request.clone()).await?;
    assert_eq!(
        std::fs::read_to_string(root.join("code.txt"))?,
        indexed.replace("line 28\n", "working last\n")
    );
    assert_eq!(std::fs::read(root.join(".git/index"))?, index);
    assert_ne!(api(&app, "POST", "git/revert", request).await?.0, 200);
    let preview = ok(&app, "GET", "git/diff?path=code.txt", Value::Null).await?;
    ok(
        &app,
        "POST",
        "git/revert",
        json!({"root":root,"path":"code.txt","digest":preview["digest"]}),
    )
    .await?;
    assert_eq!(std::fs::read_to_string(root.join("code.txt"))?, indexed);
    std::fs::write(root.join("binary"), [0, 9, 8])?;
    std::fs::remove_file(root.join("deleted"))?;
    for path in ["binary", "deleted"] {
        let preview = ok(&app, "GET", &format!("git/diff?path={path}"), Value::Null).await?;
        ok(
            &app,
            "POST",
            "git/revert",
            json!({"root":root,"path":path,"digest":preview["digest"]}),
        )
        .await?;
    }
    assert_eq!(std::fs::read(root.join("binary"))?, [0, 1, 2]);
    assert_eq!(
        std::fs::read_to_string(root.join("deleted"))?,
        "restore me\n"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(
            std::fs::metadata(root.join("deleted"))?
                .permissions()
                .mode()
                & 0o111,
            0
        );
    }
    std::fs::write(root.join("eof"), "after")?;
    let eof = ok(&app, "GET", "git/diff?path=eof", Value::Null).await?;
    ok(
        &app,
        "POST",
        "git/revert",
        json!({"root":root,"path":"eof","digest":eof["digest"],"hunk_id":eof["hunks"][0]["id"]}),
    )
    .await?;
    assert_eq!(std::fs::read(root.join("eof"))?, b"before");
    std::fs::write(root.join("new.txt"), "new file")?;
    let preview = ok(&app, "GET", "git/diff?path=new.txt", Value::Null).await?;
    let request = json!({"root":root,"path":"new.txt","digest":preview["digest"]});
    assert_ne!(
        api(&app, "POST", "git/revert", request.clone()).await?.0,
        200
    );
    assert!(root.join("new.txt").exists());
    let mut request = request;
    request["delete_untracked"] = json!(true);
    ok(&app, "POST", "git/revert", request).await?;
    assert!(!root.join("new.txt").exists());
    #[cfg(unix)]
    {
        std::fs::remove_file(root.join("link"))?;
        let link = ok(&app, "GET", "git/diff?path=link", Value::Null).await?;
        assert_ne!(api(&app,"POST","git/revert",json!({"root":root,"path":"link","digest":link["digest"],"hunk_id":link["hunks"][0]["id"]})).await?.0,200);
        assert!(!root.join("link").exists());
    }
    assert_eq!(std::fs::read(root.join(".git/index"))?, index);
    assert!(!root.join(".git/index.lock").exists());
    Ok(())
}

#[tokio::test]
async fn changes_surface_unborn_comparison_and_large_file_limits_are_explicit() -> Result<()> {
    let (_temp, app) = fixture()?;
    let root = &app.default_workspace;
    init_git(root).await?;
    std::fs::write(root.join("new.txt"), "index\n")?;
    worktrees::git(root, &["add", "new.txt"], None).await?;
    std::fs::write(root.join("new.txt"), "work\nlast")?;
    let status = ok(&app, "GET", "git/review-status", Value::Null).await?;
    assert_eq!(status["metrics_basis"], "empty-tree");
    assert_eq!(status["additions"], 2);
    assert_eq!(status["deletions"], 0);
    assert_eq!(status["index_additions"], 1);
    assert_eq!(status["worktree_additions"], 2);
    assert_eq!(status["worktree_deletions"], 1);
    let preview = ok(
        &app,
        "GET",
        "git/review-diff?path=new.txt&mode=uncommitted",
        Value::Null,
    )
    .await?;
    assert!(
        preview["diff"]
            .as_str()
            .unwrap()
            .contains("+work\n+last\n\\ No newline at end of file")
    );
    let old = ok(
        &app,
        "GET",
        "git/review-file?path=new.txt&mode=uncommitted&side=old",
        Value::Null,
    )
    .await?;
    assert_eq!(old["content"], "");
    assert_eq!(old["digest"], preview["digest"]);
    std::fs::write(root.join("large.txt"), vec![b'x'; 1_000_001])?;
    let status = ok(&app, "GET", "git/review-status", Value::Null).await?;
    assert_eq!(status["metrics_complete"], false);
    let file = status["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "large.txt")
        .unwrap();
    assert_eq!(file["limited"], true);
    assert!(file["additions"].is_null());
    assert_eq!(file["binary"], false);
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
