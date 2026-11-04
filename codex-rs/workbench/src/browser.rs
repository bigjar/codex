//! Workbench-owned browser driver. The embedded kernel only sees typed tools.
use crate::runtime::RunContext;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{path::PathBuf, process::Stdio, sync::Arc, sync::Mutex, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    sync::Semaphore,
};

pub struct BrowserService {
    process: Mutex<Option<ServiceProcess>>,
    startup: Semaphore,
    data_dir: Option<PathBuf>,
}
impl Default for BrowserService {
    fn default() -> Self {
        Self {
            process: Mutex::new(None),
            startup: Semaphore::new(1),
            data_dir: None,
        }
    }
}
struct ServiceProcess {
    child: Child,
    connection: Connection,
}
#[derive(Clone)]
struct Connection {
    address: String,
    token: String,
    client: reqwest::Client,
}
impl Connection {
    async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let response = self
            .client
            .post(format!("{}{path}", self.address))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await?
            .error_for_status()?;
        let bytes = response.bytes().await?;
        ensure!(
            bytes.len()
                <= if path == "/downloads" {
                    14_000_000
                } else if matches!(path, "/view" | "/capture") {
                    1_600_000
                } else {
                    1_200_000
                },
            "浏览器返回结果过大"
        );
        Ok(serde_json::from_slice(&bytes)?)
    }
}
impl BrowserService {
    /// Host-owned storage. No model/UI request may select this filesystem root.
    pub fn with_data_dir(data_dir: PathBuf) -> Self {
        Self {
            data_dir: Some(data_dir),
            ..Default::default()
        }
    }

    pub async fn control(&self, session: &str, action: &str) -> Result<Value> {
        ensure!(
            matches!(action, "takeover" | "release"),
            "浏览器接管动作无效"
        );
        self.connection()
            .await?
            .post("/control", &json!({"session":session,"action":action}))
            .await
    }

    pub async fn downloads(
        &self,
        session: &str,
        action: &str,
        download: Option<&str>,
    ) -> Result<Value> {
        ensure!(matches!(action, "list" | "read" | "delete"), "下载动作无效");
        self.connection()
            .await?
            .post(
                "/downloads",
                &json!({"session":session,"action":action,"download_id":download}),
            )
            .await
    }

    pub async fn capture_view(&self, session: &str, view: &str, sequence: u64) -> Result<Value> {
        self.existing_connection()?
            .ok_or_else(|| anyhow::anyhow!("浏览器画面不存在"))?
            .post(
                "/capture",
                &json!({"session":session,"view_id":view,"frame_seq":sequence}),
            )
            .await
    }

    pub async fn clear_profile(&self, session: &str, input_id: &str) -> Result<Value> {
        self.connection()
            .await?
            .post(
                "/profile",
                &json!({"session":session,"action":"clear","input_id":input_id}),
            )
            .await
    }
    pub async fn external(&self, session: &str, body: &Value) -> Result<Value> {
        let mut body = body.clone();
        ensure!(
            matches!(
                body["action"].as_str(),
                Some(
                    "list"
                        | "attach"
                        | "detach"
                        | "extension_pair"
                        | "extension_status"
                        | "extension_attach"
                        | "extension_cancel"
                )
            ),
            "外部浏览器动作无效"
        );
        body["session"] = json!(session);
        self.connection().await?.post("/external", &body).await
    }
    pub async fn selection(&self, session: &str, view: &str) -> Result<Value> {
        self.existing_connection()?
            .ok_or_else(|| anyhow::anyhow!("浏览器画面不存在"))?
            .post("/selection", &json!({"session":session,"view_id":view}))
            .await
    }
    fn existing_connection(&self) -> Result<Option<Connection>> {
        let mut process = self
            .process
            .lock()
            .map_err(|_| anyhow::anyhow!("浏览器进程锁损坏"))?;
        if let Some(current) = process.as_mut()
            && current.child.try_wait()?.is_none()
        {
            return Ok(Some(current.connection.clone()));
        }
        *process = None;
        Ok(None)
    }
    pub async fn view(
        &self,
        session: &str,
        after: Option<u64>,
        tab: Option<&str>,
    ) -> Result<Value> {
        let Some(connection) = self.existing_connection()? else {
            return Ok(json!({"ok":true,"result":{"open":false}}));
        };
        tokio::time::timeout(
            Duration::from_secs(4),
            connection.post(
                "/view",
                &json!({"session":session,"after":after,"tab_id":tab}),
            ),
        )
        .await?
    }
    pub async fn input(&self, session: &str, mut body: Value) -> Result<Value> {
        body["session"] = json!(session);
        let connection = if body["action"] == "navigate" {
            self.connection().await?
        } else {
            self.existing_connection()?
                .ok_or_else(|| anyhow::anyhow!("浏览器页面不存在"))?
        };
        connection.post("/input", &body).await
    }
    async fn connection(&self) -> Result<Connection> {
        let _startup = self.startup.acquire().await?;
        {
            let mut process = self
                .process
                .lock()
                .map_err(|_| anyhow::anyhow!("浏览器进程锁损坏"))?;
            if let Some(current) = process.as_mut()
                && current.child.try_wait()?.is_none()
            {
                return Ok(current.connection.clone());
            }
            *process = None;
        }
        let script = std::env::var_os("WORKBENCH_BROWSER_SERVICE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../workbench/browser/dist/server.js")
            });
        ensure!(
            script.is_file(),
            "浏览器服务未构建，请运行 workbench/scripts/build.sh"
        );
        let token = format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let mut command = Command::new(
            std::env::var_os("WORKBENCH_BROWSER_NODE").unwrap_or_else(|| "node".into()),
        );
        command.arg(script).env_clear();
        if let Some(directory) = &self.data_dir {
            ensure!(directory.is_absolute(), "浏览器数据目录必须是绝对路径");
            command.env("WORKBENCH_BROWSER_DATA_DIR", directory);
        }
        // The browser process never receives model keys or arbitrary host secrets.
        for key in [
            "PATH",
            "HOME",
            "TMPDIR",
            "TEMP",
            "SystemRoot",
            "DISPLAY",
            "XAUTHORITY",
            "PLAYWRIGHT_BROWSERS_PATH",
            "WORKBENCH_BROWSER_HEADLESS",
            "WORKBENCH_BROWSER_EXECUTABLE_PATH",
            "WORKBENCH_BROWSER_TIMEOUT_MS",
            "ELECTRON_RUN_AS_NODE",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        let mut child = command
            .env("WORKBENCH_BROWSER_TOKEN", &token)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .context("启动浏览器服务失败（需要 Node.js 和 Playwright Chromium）")?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("浏览器服务没有启动输出"))?;
        let line = tokio::time::timeout(
            Duration::from_secs(10),
            BufReader::new(stdout).lines().next_line(),
        )
        .await??
        .ok_or_else(|| anyhow::anyhow!("浏览器服务启动失败"))?;
        let startup: Value = serde_json::from_str(&line)?;
        let address = startup["address"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("浏览器服务地址缺失"))?;
        let url = url::Url::parse(address)?;
        ensure!(
            url.scheme() == "http"
                && url.host_str() == Some("127.0.0.1")
                && url.port().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "浏览器服务必须监听本机随机端口"
        );
        let connection = Connection {
            address: address.into(),
            token,
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(65))
                .build()?,
        };
        *self
            .process
            .lock()
            .map_err(|_| anyhow::anyhow!("浏览器进程锁损坏"))? = Some(ServiceProcess {
            child,
            connection: connection.clone(),
        });
        Ok(connection)
    }

    pub async fn call(ctx: Arc<RunContext>, tool: &str, args: Value, call: &str) -> Result<Value> {
        let mut args = args;
        if tool == "browser_upload" {
            let files = args
                .as_object_mut()
                .and_then(|o| o.remove("_files"))
                .ok_or_else(|| anyhow::anyhow!("上传内容未经过本次审批"))?;
            args["files"] = files;
            args.as_object_mut().map(|o| o.remove("paths"));
        }
        let connection = tokio::select! {
            biased;
            _ = ctx.cancel.cancelled() => anyhow::bail!("任务已取消"),
            result = ctx.app.browser.connection() => result?,
        };
        ensure!(!ctx.cancel.is_cancelled(), "任务已取消");
        let session = crate::types::sha(
            format!("{}:{}", ctx.request.workspace_id, ctx.request.thread_id).as_bytes(),
        );
        let body = json!({"session":session,"run":ctx.rid,"call":crate::types::sha(call.as_bytes()),"tool":tool,"args":args});
        let response = tokio::select! {
            biased;
            _ = ctx.cancel.cancelled() => {
                let _ = tokio::time::timeout(Duration::from_secs(3), connection.post("/cancel", &json!({"run":ctx.rid}))).await;
                return Ok(json!({"ok":false,"error":"浏览器操作已取消；已发送操作需核对结果","outcome_unknown":!crate::tools::read_only(tool)}));
            },
            response = connection.post("/command", &body) => response,
        };
        match response {
            Ok(mut value) => {
                if tool == "browser_screenshot" && value["ok"] == true {
                    crate::browser_media::capture(&ctx, &mut value)?;
                }
                Ok(value)
            }
            Err(error) => {
                let _ = tokio::time::timeout(
                    Duration::from_secs(3),
                    connection.post("/cancel", &json!({"run":ctx.rid})),
                )
                .await;
                Ok(
                    json!({"ok":false,"error":format!("浏览器服务失联：{error}"),"outcome_unknown":!crate::tools::read_only(tool)}),
                )
            }
        }
    }

    pub async fn cancel(&self, run: &str) {
        let connection = self
            .process
            .lock()
            .ok()
            .and_then(|process| process.as_ref().map(|process| process.connection.clone()));
        if let Some(connection) = connection {
            let _ = tokio::time::timeout(
                Duration::from_secs(3),
                connection.post("/cancel", &json!({"run":run})),
            )
            .await;
        }
    }
    pub async fn finish(&self, run: &str) -> bool {
        let connection = self
            .process
            .lock()
            .ok()
            .and_then(|process| process.as_ref().map(|process| process.connection.clone()));
        let Some(connection) = connection else {
            return false;
        };
        tokio::time::timeout(
            Duration::from_secs(3),
            connection.post("/finish", &json!({"run":run})),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .is_some_and(|value| value["ok"] == true && value["preserved"].as_u64().unwrap_or(0) > 0)
    }

    pub async fn shutdown(&self) {
        let Ok(_startup) = self.startup.acquire().await else {
            return;
        };
        let process = self
            .process
            .lock()
            .ok()
            .and_then(|mut process| process.take());
        let Some(mut process) = process else {
            return;
        };
        let _ = tokio::time::timeout(
            Duration::from_secs(3),
            process.connection.post("/shutdown", &json!({})),
        )
        .await;
        // EOF is a second shutdown signal if HTTP was already unavailable.
        drop(process.child.stdin.take());
        if tokio::time::timeout(Duration::from_secs(3), process.child.wait())
            .await
            .is_err()
        {
            let _ = process.child.kill().await;
        }
    }
}
