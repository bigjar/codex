#![cfg(feature = "app-server")]
#![allow(clippy::unwrap_used)]
use anyhow::{Result, ensure};
use std::{
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::io::{AsyncBufReadExt, BufReader};

/// Cargo refreshes CARGO_BIN_EXE's inode even when its contents are unchanged.
/// Exercise an unexecuted copy, not a prewarmed host or a readiness-string stub.
#[tokio::test]
async fn fresh_host_image_serves_api_within_original_startup_deadline() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    std::fs::create_dir(&root)?;
    let executable = temp.path().join("codex-workbench");
    std::fs::copy(env!("CARGO_BIN_EXE_codex-workbench"), &executable)?;
    let start = Instant::now();
    let deadline = Duration::from_secs(15);
    let mut child = tokio::process::Command::new(&executable)
        .args(["--port", "0", "--workspace"])
        .arg(&root)
        .arg("--data")
        .arg(temp.path().join("data"))
        .env("CODEX_HOME", temp.path().join("kernel-home"))
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let pid = child.id().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let result = tokio::time::timeout(deadline.saturating_sub(start.elapsed()), async {
        let line = lines
            .next_line()
            .await?
            .ok_or_else(|| anyhow::anyhow!("宿主未就绪即退出"))?;
        let base = line
            .split('：')
            .nth(1)
            .ok_or_else(|| anyhow::anyhow!("宿主就绪消息无效：{line}"))?;
        let response = reqwest::Client::new()
            .get(format!("{base}/api/health"))
            .send()
            .await?;
        ensure!(response.status().is_success(), "宿主API尚未就绪");
        let status: serde_json::Value = response.json().await?;
        ensure!(
            status["kernel"]["app_server"] == true,
            "不是监督下的官方内核宿主"
        );
        Ok::<_, anyhow::Error>(())
    })
    .await;
    let elapsed = start.elapsed();
    child.kill().await?;
    result??;
    ensure!(elapsed < deadline, "包含spawn的总启动耗时超限：{elapsed:?}");
    #[cfg(unix)]
    assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1, "宿主未被回收");
    Ok(())
}
