#![allow(clippy::unwrap_used)]
use anyhow::Result;
use codex_workbench::{Workbench, artifacts::latex, workspace::Scope};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};
fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>, Scope)> {
    let temporary = tempfile::tempdir()?;
    let root = temporary.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temporary.path().join("data"), root)?;
    let scope = Scope::resolve(&app, "default", "")?;
    Ok((temporary, app, scope))
}
async fn request(
    app: &Arc<Workbench>,
    scope: &Scope,
    method: &str,
    parts: &[&str],
    body: Value,
) -> Result<Value> {
    latex::handle(app.clone(), scope, method, parts, &body).await
}
#[tokio::test]
async fn tex_project_creation_main_selection_and_source_versions_are_explicit() -> Result<()> {
    let (_temporary, app, scope) = fixture()?;
    let created = request(
        &app,
        &scope,
        "POST",
        &["create"],
        json!({"root":scope.root,"project":"paper"}),
    )
    .await?;
    assert_eq!(created["main"], "main.tex");
    assert!(scope.root.join("paper/main.tex").is_file());
    assert!(
        request(
            &app,
            &scope,
            "POST",
            &["create"],
            json!({"root":scope.root,"project":"paper"})
        )
        .await
        .is_err()
    );
    std::fs::write(
        scope.root.join("paper/other.tex"),
        "\\documentclass{article}\\begin{document}Other\\end{document}",
    )?;
    let discovered = request(
        &app,
        &scope,
        "GET",
        &["project"],
        json!({"project":"paper"}),
    )
    .await?;
    let selected=request(&app,&scope,"POST",&["main"],json!({"root":scope.root,"project":"paper","main":"other.tex","project_digest":discovered["project_digest"]})).await?;
    assert_eq!(selected["main"], "other.tex");
    assert_ne!(selected["project_digest"], discovered["project_digest"]);
    assert!(request(&app,&scope,"POST",&["main"],json!({"root":scope.root,"project":"paper","main":"main.tex","project_digest":discovered["project_digest"]})).await.is_err());
    assert!(
        request(
            &app,
            &scope,
            "GET",
            &["project"],
            json!({"project":"../outside"})
        )
        .await
        .is_err()
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            scope.root.join("paper/main.tex"),
            scope.root.join("paper/linked.tex"),
        )?;
        assert!(
            request(
                &app,
                &scope,
                "GET",
                &["project"],
                json!({"project":"paper"})
            )
            .await
            .is_err()
        );
    }
    Ok(())
}
#[cfg(target_os = "macos")]
fn prepared(app: &Workbench) -> Result<()> {
    let source = std::env::var_os("WORKBENCH_TEST_TECTONIC_ROOT").ok_or_else(|| {
        anyhow::anyhow!(
            "Set WORKBENCH_TEST_TECTONIC_ROOT to the SHA-verified real Tectonic fixture folder"
        )
    })?;
    let source = Path::new(&source);
    let root = app.data.join("artifact-tools/tectonic-0.17.0");
    std::fs::create_dir_all(&root)?;
    let bytes = std::fs::read(source.join("tectonic"))?;
    assert_eq!(
        codex_workbench::types::sha(&bytes),
        "b52b5a730e2b0b33087304f7720f649603953f270a6b1c88bb031e1ae01f7f9c"
    );
    std::fs::copy(source.join("tectonic"), root.join("tectonic"))?;
    for entry in walkdir::WalkDir::new(source.join("tex-cache")).follow_links(false) {
        let entry = entry?;
        assert!(!entry.file_type().is_symlink());
        let target = root
            .join("cache")
            .join(entry.path().strip_prefix(source.join("tex-cache"))?);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(target)?
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    std::fs::write(
        root.join("installation.json"),
        serde_json::to_vec(
            &json!({"version":"0.17.0","binary_sha256":codex_workbench::types::sha(&bytes),"release_sha256":"a3f1cac7c5678f01661a92212f58480ae3b0634115d880dbc59e2953ded45667","source":"SHA verified official compiler; original generic dependency download already recorded"}),
        )?,
    )?;
    Ok(())
}
#[cfg(target_os = "macos")]
async fn finished(app: &Arc<Workbench>, scope: &Scope, id: &str) -> Result<Value> {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let job = request(app, scope, "GET", &["jobs", id], json!({})).await?;
            if job["status"] != "running" {
                return Ok(job);
            }
            tokio::time::sleep(Duration::from_millis(30)).await
        }
    })
    .await?
}
#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "Requires real SHA-verified Tectonic0.17.0 and warmed base cache; no fake compiler"]
async fn real_offline_tectonic_compile_diagnostics_private_read_denial_cancel_and_owned_shutdown()
-> Result<()> {
    let (_temporary, app, scope) = fixture()?;
    prepared(&app)?;
    let source =
        "\\documentclass{article}\n\\begin{document}Real offline compiler $x^2$.\\end{document}\n";
    request(
        &app,
        &scope,
        "POST",
        &["create"],
        json!({"root":scope.root,"project":"paper","content":source}),
    )
    .await?;
    let start = |name: &str| {
        let app = app.clone();
        let scope = scope.clone();
        let name = name.to_owned();
        async move {
            let project = request(
                &app,
                &scope,
                "GET",
                &["project"],
                json!({"project":"paper"}),
            )
            .await?;
            request(&app,&scope,"POST",&["compile"],json!({"root":scope.root,"project":"paper","project_digest":project["project_digest"],"reviewed":true,"request_id":name})).await
        }
    };
    let job = start("real-ok").await?;
    let done = finished(&app, &scope, job["id"].as_str().unwrap()).await?;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(done["network"], false);
    assert_eq!(done["shell_escape"], false);
    assert_eq!(done["preview"]["kind"], "pdf");
    assert!(
        done["preview"]["parts"]
            .to_string()
            .contains("Real offline compiler")
    );
    assert_eq!(
        std::fs::read_to_string(scope.root.join("paper/main.tex"))?,
        source
    );
    std::fs::write(
        scope.root.join("paper/main.tex"),
        "\\documentclass{article}\\begin{document}\\DefinitelyUndefinedLocalCommand\\end{document}",
    )?;
    let job = start("real-error").await?;
    let done = finished(&app, &scope, job["id"].as_str().unwrap()).await?;
    assert_eq!(done["status"], "failed");
    assert!(!done["diagnostics"].as_array().unwrap().is_empty());
    assert!(done["log_tail"].as_str().unwrap().contains("Undefined"));
    let protected = app.data.join("private-marker.tex");
    std::fs::write(&protected, "PRIVATE_MARKER_MUST_NOT_ENTER_PDF")?;
    std::fs::write(
        scope.root.join("paper/main.tex"),
        format!(
            "\\documentclass{{article}}\\begin{{document}}\\input{{{}}}\\end{{document}}",
            protected.display()
        ),
    )?;
    let job = start("real-denied").await?;
    let done = finished(&app, &scope, job["id"].as_str().unwrap()).await?;
    assert_eq!(done["status"], "failed");
    assert!(!done["preview"].to_string().contains("PRIVATE_MARKER"));
    std::fs::write(
        scope.root.join("paper/main.tex"),
        "\\documentclass{article}\\begin{document}\\loop\\iftrue\\repeat\\end{document}",
    )?;
    let job = start("real-cancel").await?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    request(
        &app,
        &scope,
        "POST",
        &["jobs", job["id"].as_str().unwrap(), "cancel"],
        json!({}),
    )
    .await?;
    let done = finished(&app, &scope, job["id"].as_str().unwrap()).await?;
    assert_eq!(done["status"], "cancelled", "{done}");
    if let Some(pid) = done["pid"].as_u64() {
        assert_ne!(
            unsafe { libc::kill(pid as i32, 0) },
            0,
            "owned TeX process still exists"
        )
    }
    let job = start("real-shutdown").await?;
    tokio::time::sleep(Duration::from_millis(200)).await;
    latex::shutdown(&app).await?;
    assert_eq!(
        finished(&app, &scope, job["id"].as_str().unwrap()).await?["status"],
        "cancelled"
    );
    Ok(())
}
