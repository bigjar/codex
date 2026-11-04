//! Owned JSON-lines transport. No reconnect/replay of a failed session.
use anyhow::{Result, ensure};
use codex_app_server_protocol::ClientRequest;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Child,
    sync::{Mutex, mpsc, oneshot},
};

pub(super) async fn frame(reader: &mut (impl AsyncBufRead + Unpin)) -> Result<Option<Value>> {
    let mut bytes = Vec::new();
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            ensure!(bytes.is_empty(), "app-server 输出帧未完成");
            return Ok(None);
        }
        let end = chunk.iter().position(|b| *b == b'\n');
        let count = end.map_or(chunk.len(), |n| n + 1);
        ensure!(bytes.len() + count <= 32_000_000, "app-server 输出帧超限");
        bytes.extend_from_slice(&chunk[..count]);
        reader.consume(count);
        if end.is_some() {
            return Ok(Some(serde_json::from_slice(&bytes)?));
        }
    }
}

type Reply = oneshot::Sender<Result<Value>>;
type Write = (Option<Vec<u8>>, oneshot::Sender<Result<()>>);
pub(super) struct Rpc {
    writer: Mutex<Option<mpsc::Sender<Write>>>,
    pending: Mutex<HashMap<String, Reply>>,
    sequence: AtomicU64,
}

impl Rpc {
    pub(super) fn new(mut child: Child) -> Result<(Arc<Self>, Child, mpsc::Receiver<Value>)> {
        let mut writer = child
            .stdin
            .take()
            .ok_or_else(|| anyhow::anyhow!("app-server stdin 缺失"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("app-server stdout 缺失"))?;
        let (write_tx, mut write_rx) = mpsc::channel::<Write>(8);
        tokio::spawn(async move {
            while let Some((bytes, ack)) = write_rx.recv().await {
                let stop = bytes.is_none();
                let result = async {
                    if let Some(bytes) = bytes {
                        writer.write_all(&bytes).await?;
                        writer.flush().await?;
                    } else {
                        writer.shutdown().await?;
                    }
                    Ok::<_, anyhow::Error>(())
                }
                .await;
                let failed = result.is_err();
                let _ = ack.send(result);
                if stop || failed {
                    break;
                }
            }
        });
        let rpc = Arc::new(Self {
            writer: Mutex::new(Some(write_tx)),
            pending: Mutex::new(HashMap::new()),
            sequence: AtomicU64::new(0),
        });
        let (tx, rx) = mpsc::channel(256);
        let connection = rpc.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let result = async {
                while let Some(value) = frame(&mut reader).await? {
                    if value.get("method").is_some() {
                        tx.send(value)
                            .await
                            .map_err(|_| anyhow::anyhow!("app-server 事件接收已结束"))?;
                    } else if let Some(id) = value["id"].as_str() {
                        if let Some(reply) = connection.pending.lock().await.remove(id) {
                            let result = if value.get("error").is_some() {
                                Err(anyhow::anyhow!("app-server 请求失败：{}", value["error"]))
                            } else {
                                Ok(value["result"].clone())
                            };
                            let _ = reply.send(result);
                        } else {
                            anyhow::bail!("app-server 返回未知请求 ID");
                        }
                    } else {
                        anyhow::bail!("app-server 返回无效消息");
                    }
                }
                Ok::<_, anyhow::Error>(())
            }
            .await;
            for (_, reply) in connection.pending.lock().await.drain() {
                let _ = reply.send(Err(anyhow::anyhow!("app-server 连接已结束")));
            }
            let _=tx.send(json!({"method":"workbench/transportClosed","params":{"error":result.err().map(|e|e.to_string()).unwrap_or_else(||"app-server 已退出".into())}})).await;
        });
        Ok((rpc, child, rx))
    }

    pub(super) async fn send(&self, value: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&value)?;
        bytes.push(b'\n');
        ensure!(bytes.len() <= 32_000_000, "app-server 输入帧超限");
        let writer = self
            .writer
            .lock()
            .await
            .clone()
            .ok_or_else(|| anyhow::anyhow!("app-server 已关闭"))?;
        let (tx, rx) = oneshot::channel();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            writer
                .send((Some(bytes), tx))
                .await
                .map_err(|_| anyhow::anyhow!("app-server 写入通道已关闭"))?;
            rx.await
                .map_err(|_| anyhow::anyhow!("app-server 写入未确认，不自动重放"))?
        })
        .await
        .map_err(|_| anyhow::anyhow!("app-server 写入超时，不自动重放"))?
    }

    pub(super) async fn call<T: DeserializeOwned>(&self, request: ClientRequest) -> Result<T> {
        let value = serde_json::to_value(request)?;
        let method = value["method"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("无效官方请求"))?;
        let result = self.request(method, value["params"].clone()).await?;
        serde_json::from_value(result)
            .map_err(|error| anyhow::anyhow!("app-server {method} 响应与当前官方协议不符：{error}"))
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = format!("wb-{}", self.sequence.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id.clone(), tx);
        if let Err(error) = self
            .send(json!({"id":id,"method":method,"params":params}))
            .await
        {
            self.pending.lock().await.remove(&id);
            return Err(error);
        }
        let response = tokio::time::timeout(std::time::Duration::from_secs(30), rx).await;
        self.pending.lock().await.remove(&id);
        response.map_err(|_| anyhow::anyhow!("app-server 请求超时，不自动重放"))??
    }

    pub(super) async fn close(&self) {
        let writer = self.writer.lock().await.take();
        if let Some(writer) = writer {
            let (tx, rx) = oneshot::channel();
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), async {
                if writer.send((None, tx)).await.is_ok() {
                    let _ = rx.await;
                }
            })
            .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn frames_require_json_newline_and_preserve_message_boundaries() -> Result<()> {
        let mut reader = BufReader::new(&b"{\"id\":1}\n{\"id\":2}\n"[..]);
        assert_eq!(frame(&mut reader).await?, Some(json!({"id":1})));
        assert_eq!(frame(&mut reader).await?, Some(json!({"id":2})));
        assert_eq!(frame(&mut reader).await?, None);
        assert!(
            frame(&mut BufReader::new(&b"{\"id\":1}"[..]))
                .await
                .is_err()
        );
        assert!(
            frame(&mut BufReader::new(&b"not JSON\n"[..]))
                .await
                .is_err()
        );
        Ok(())
    }
    #[tokio::test]
    async fn oversized_frames_fail_before_json_parsing() {
        let oversized = vec![b' '; 32_000_001];
        assert!(
            frame(&mut BufReader::new(oversized.as_slice()))
                .await
                .is_err()
        );
    }
}
