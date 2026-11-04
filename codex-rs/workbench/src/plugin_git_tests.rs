#![allow(clippy::expect_used)]
use super::*;
use axum::{Router, body::Body, extract::State, http::Request, response::Response, routing::any};
use tokio::io::AsyncWriteExt;
async fn http_git(State(root): State<PathBuf>, request: Request<Body>) -> Response {
    let (parts, body) = request.into_parts();
    let bytes = match axum::body::to_bytes(body, 1_000_000).await {
        Ok(v) => v,
        Err(_) => {
            return Response::builder()
                .status(413)
                .body(Body::empty())
                .expect("response");
        }
    };
    let result = async {
        let mut child = tokio::process::Command::new("/usr/bin/git")
            .arg("http-backend")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_PROJECT_ROOT", root)
            .env("GIT_HTTP_EXPORT_ALL", "1")
            .env("REQUEST_METHOD", parts.method.as_str())
            .env("PATH_INFO", parts.uri.path())
            .env("QUERY_STRING", parts.uri.query().unwrap_or(""))
            .env(
                "CONTENT_TYPE",
                parts
                    .headers
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or(""),
            )
            .env("CONTENT_LENGTH", bytes.len().to_string())
            .env(
                "GIT_PROTOCOL",
                parts
                    .headers
                    .get("git-protocol")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or(""),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        if let Some(mut input) = child.stdin.take() {
            input.write_all(&bytes).await?;
            input.shutdown().await?;
        }
        let output = child.wait_with_output().await?;
        let split = output
            .stdout
            .windows(4)
            .position(|v| v == b"\r\n\r\n")
            .ok_or_else(|| anyhow::anyhow!("CGI header missing"))?;
        let mut response = Response::builder();
        for line in std::str::from_utf8(&output.stdout[..split])?.split("\r\n") {
            if let Some((key, value)) = line.split_once(':') {
                if key.eq_ignore_ascii_case("status") {
                    response = response.status(
                        value
                            .split_whitespace()
                            .next()
                            .unwrap_or("500")
                            .parse::<u16>()?,
                    )
                } else {
                    response = response.header(key, value.trim());
                }
            }
        }
        Ok::<_, anyhow::Error>(response.body(Body::from(output.stdout[split + 4..].to_vec()))?)
    }
    .await;
    result.unwrap_or_else(|_| {
        Response::builder()
            .status(500)
            .body(Body::empty())
            .expect("response")
    })
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn verified_git_subdirectory_fixed_commit_and_stable_archive_without_checkout() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let repo = temp.path().join("source.git");
    std::fs::create_dir(&root)?;
    std::fs::create_dir(&repo)?;
    let run = |args: &[&str]| -> Result<Vec<u8>> {
        let output = std::process::Command::new("/usr/bin/git")
            .args(["-c", "core.hooksPath=/dev/null", "-c", "credential.helper="])
            .args(args)
            .current_dir(&repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()?;
        ensure!(
            output.status.success(),
            "fixture git {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(output.stdout)
    };
    run(&["init"])?;
    let plugin = repo.join("plugins/demo/.codex-plugin");
    std::fs::create_dir_all(&plugin)?;
    std::fs::write(plugin.join("plugin.json"), "{\"name\":\"demo\"}")?;
    std::fs::write(repo.join("outside.txt"), "not part of plugin")?;
    run(&["add", "."])?;
    run(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.test",
        "commit",
        "-m",
        "fixture",
    ])?;
    let commit = String::from_utf8(run(&["rev-parse", "HEAD"])?)?
        .trim()
        .to_owned();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let server_root = temp.path().to_path_buf();
    let server = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            Router::new()
                .fallback(any(http_git))
                .with_state(server_root),
        )
        .await;
    });
    let app = Workbench::open(temp.path().join("data"), root)?;
    let descriptor =
        json!({"url":format!("http://{address}/source.git"),"sha":commit,"path":"plugins/demo"});
    let (_, first, receipt) = acquire(&app, &descriptor).await?;
    let (_, second, _) = acquire(&app, &descriptor).await?;
    assert_eq!(receipt["git_commit_verified"], true);
    assert_eq!(receipt["commit"], commit);
    assert_eq!(first, second);
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(first.as_slice()));
    let names = archive
        .entries()?
        .map(|v| {
            v.and_then(|entry| {
                assert_eq!(entry.header().mtime()?, 0);
                Ok(entry.path()?.to_string_lossy().to_string())
            })
        })
        .collect::<std::io::Result<Vec<_>>>()?;
    assert!(
        names
            .iter()
            .any(|n| n.ends_with(".codex-plugin/plugin.json"))
    );
    assert!(!names.iter().any(|n| n.contains("outside.txt")));
    assert!(!app.data.join("plugin-git").read_dir()?.any(|v| v.is_ok()));
    server.abort();
    Ok(())
}
