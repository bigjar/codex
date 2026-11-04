//! Version-matched official wire types; product events remain a separate projection.
use super::client::Rpc;
use anyhow::{Result, ensure};
use codex_app_server_protocol::{
    ClientInfo, ClientNotification, ClientRequest, InitializeCapabilities, InitializeParams,
    InitializeResponse, RequestId,
};
use serde_json::Value;
use std::path::Path;

pub(super) async fn initialize(rpc: &Rpc, home: &Path) -> Result<Value> {
    let response: InitializeResponse = rpc
        .call(ClientRequest::Initialize {
            request_id: RequestId::Integer(0),
            params: InitializeParams {
                client_info: ClientInfo {
                    name: "nexus-workbench".into(),
                    version: env!("CARGO_PKG_VERSION").into(),
                    ..Default::default()
                },
                capabilities: Some(InitializeCapabilities {
                    experimental_api: true,
                    ..Default::default()
                }),
            },
        })
        .await?;
    ensure!(
        response.codex_home.as_path().canonicalize()? == home.canonicalize()?,
        "app-server 初始化数据目录不匹配"
    );
    rpc.send(serde_json::to_value(ClientNotification::Initialized)?)
        .await?;
    Ok(serde_json::to_value(response)?)
}
