//! One private history-only JSON-lines connection; never the computer task lease.
use super::*;
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
};
pub(super) struct Driver {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}
impl Driver {
    pub(super) async fn spawn(app: &Workbench, cancel: &CancellationToken) -> Result<Self> {
        ensure!(
            cfg!(target_os = "macos"),
            "本地计算机历史仅支持已验证的macOS AX驱动"
        );
        let path = app
            .computer_history
            .program
            .clone()
            .unwrap_or_else(crate::computer::helper_path);
        ensure!(
            path.is_absolute() && !std::fs::symlink_metadata(&path)?.is_symlink(),
            "历史驱动路径无效"
        );
        let path = path.canonicalize()?;
        let metadata = std::fs::metadata(&path)?;
        ensure!(metadata.is_file(), "历史驱动不是普通文件");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(
                metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o022 == 0,
                "历史驱动所有权或权限无效"
            );
        }
        ensure!(!cancel.is_cancelled(), "历史操作已取消");
        let mut command = Command::new(path);
        command.arg("--history-only").env_clear();
        for key in ["HOME", "TMPDIR", "LANG"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn().context("无法启动本地历史只读驱动")?;
        let input = child.stdin.take().context("历史驱动stdin缺失")?;
        let output = BufReader::new(child.stdout.take().context("历史驱动stdout缺失")?);
        let mut driver = Self {
            child,
            input,
            output,
        };
        let handshake = driver
            .request(json!({"action":"history_status"}), cancel)
            .await;
        match handshake {
            Ok(value) if value["history_protocol"] == 1 && value["mode"] == "history-only" => {
                Ok(driver)
            }
            _ => {
                driver.stop().await;
                anyhow::bail!("历史驱动协议不兼容或不可用；未启用普通桌面操作");
            }
        }
    }
    pub(super) async fn request(
        &mut self,
        value: Value,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        let bytes = serde_json::to_vec(&value)?;
        ensure!(bytes.len() <= 65_536, "历史驱动请求过大");
        let io = async {
            self.input.write_all(&bytes).await?;
            self.input.write_all(b"\n").await?;
            self.input.flush().await?;
            let mut line = String::new();
            let count = (&mut self.output)
                .take(262_145)
                .read_line(&mut line)
                .await?;
            ensure!(
                count > 0 && count <= 262_144 && line.ends_with('\n'),
                "历史驱动响应无效或过大"
            );
            let value: Value = serde_json::from_str(&line)?;
            ensure!(value["ok"] == true, "历史驱动拒绝操作");
            Ok::<Value, anyhow::Error>(value["result"].clone())
        };
        tokio::select! {biased;_=cancel.cancelled()=>anyhow::bail!("历史操作已取消"),value=tokio::time::timeout(Duration::from_secs(5),io)=>value.context("历史驱动超时；停止采集")?}
    }
    pub(super) async fn stop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.child.id() {
            unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGTERM) };
        }
        if tokio::time::timeout(Duration::from_millis(500), self.child.wait())
            .await
            .is_err()
        {
            #[cfg(unix)]
            if let Some(pid) = self.child.id() {
                unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGKILL) };
            }
            let _ = self.child.kill().await;
            let _ = self.child.wait().await;
        }
    }
}
