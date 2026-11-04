//! Product metadata maps to official session lifecycle, without replay on failure.
mod menu;
mod project_move;
use super::sessions::{self, Connection};
use crate::Workbench;
use anyhow::{Result, ensure};
use codex_app_server_protocol::*;
pub(crate) use menu::{
    delete_operation, delete_preview, delete_thread, read_state, refresh_read_states,
    update_read_state,
};
pub(crate) use project_move::{move_operation, move_preview, move_project};
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) async fn update(app: Arc<Workbench>, id: &str, patch: Value) -> Result<Value> {
    let _gate = app.configuration_gate.acquire().await?;
    let operation = patch["operation_id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| crate::types::id("session-metadata"));
    ensure!(crate::types::valid_id(&operation), "操作标识无效");
    let fingerprint = crate::types::sha(json!([id, patch]).to_string().as_bytes());
    if let Some(saved) = app.store.entity("session_operation", &operation)? {
        ensure!(
            saved["fingerprint"] == fingerprint && saved["status"] == "completed",
            "操作结果未确认或参数不符，禁止重放"
        );
        return Ok(saved["result"].clone());
    }
    super::workflows::ensure_ready(&app, id)?;
    let mut host = app
        .store
        .entity("thread", id)?
        .ok_or_else(|| anyhow::anyhow!("会话不存在"))?;
    ensure!(
        !app.store
            .active_runs()?
            .iter()
            .any(|run| run["thread_id"] == id),
        "请等待会话运行结束"
    );
    ensure!(
        !app.runtime
            .active
            .lock()
            .await
            .values()
            .any(|ctx| ctx.request.thread_id == id),
        "会话仍在收尾"
    );
    for field in ["pinned", "archived"] {
        if let Some(value) = patch.get(field) {
            ensure!(value.is_boolean(), "会话状态必须为布尔值");
            host[field] = value.clone();
        }
    }
    if let Some(title) = patch.get("title") {
        ensure!(
            title.as_str().is_some_and(|s| !s.trim().is_empty()
                && s.len() <= 240
                && !s.chars().any(char::is_control)),
            "会话标题无效"
        );
        host["title"] = title.clone();
    }
    let prior = app
        .store
        .entity("thread", id)?
        .ok_or_else(|| anyhow::anyhow!("会话不存在"))?;
    let changed = host["title"] != prior["title"] || host["archived"] != prior["archived"];
    let Some(mapping) = app.store.entity("kernel_thread", id)?.filter(|_| changed) else {
        app.store.put("thread", id, host)?;
        return Ok(json!({"saved":true,"native_applied":false}));
    };
    let _query = app.runtime.session_queries.acquire().await?;
    let home = sessions::home(&app)?;
    let mut connection = Connection::open(&app, &home, None).await?;
    if let Err(error) = sessions::read_bound(&connection.rpc, &home, &mapping).await {
        let _ = connection.close().await;
        return Err(error);
    }
    let mut record = json!({"id":operation,"thread_id":id,"fingerprint":fingerprint,"patch":patch,"mapping":mapping,"status":"executing","created_at":crate::types::now()});
    app.store.put_entities(&[
        (
            "session_operation".into(),
            operation.clone(),
            record.clone(),
        ),
        (
            "workflow_lock".into(),
            id.into(),
            json!({"operation_id":operation,"status":"executing"}),
        ),
    ])?;
    let result = async {
        let native_id = mapping["id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("官方会话身份缺失"))?
            .to_string();
        if host["title"] != prior["title"] {
            let _: ThreadSetNameResponse = connection
                .rpc
                .call(ClientRequest::ThreadSetName {
                    request_id: RequestId::Integer(0),
                    params: ThreadSetNameParams {
                        thread_id: native_id.clone(),
                        name: host["title"].as_str().unwrap_or("").into(),
                    },
                })
                .await?;
        }
        if host["archived"] != prior["archived"] {
            if host["archived"] == true {
                let _: ThreadArchiveResponse = connection
                    .rpc
                    .call(ClientRequest::ThreadArchive {
                        request_id: RequestId::Integer(0),
                        params: ThreadArchiveParams {
                            thread_id: native_id.clone(),
                        },
                    })
                    .await?;
            } else {
                let _: ThreadUnarchiveResponse = connection
                    .rpc
                    .call(ClientRequest::ThreadUnarchive {
                        request_id: RequestId::Integer(0),
                        params: ThreadUnarchiveParams {
                            thread_id: native_id.clone(),
                        },
                    })
                    .await?;
            }
        }
        let observed: ThreadReadResponse = connection
            .rpc
            .call(ClientRequest::ThreadRead {
                request_id: RequestId::Integer(0),
                params: ThreadReadParams {
                    thread_id: native_id.clone(),
                    include_turns: false,
                },
            })
            .await?;
        ensure!(observed.thread.id == native_id, "官方返回会话身份不符");
        sessions::validate_new(&home, &observed.thread)?;
        record["native_result"] = serde_json::to_value(&observed.thread)?;
        app.store
            .put("session_operation", &operation, record.clone())?;
        Ok::<_, anyhow::Error>(observed.thread)
    }
    .await;
    let closed = connection.close().await;
    let result = result.and_then(|thread| closed.map(|_| thread));
    match result {
        Ok(mut native) => {
            native.status = ThreadStatus::NotLoaded;
            let result =
                json!({"saved":true,"thread_id":id,"native_applied":true,"operation_id":operation});
            record["status"] = json!("completed");
            record["result"] = result.clone();
            app.store.put_entities(&[("thread".into(),id.into(),host),("kernel_thread".into(),id.into(),json!({"id":native.id,"rollout":native.path,"workspace":mapping["workspace"]})),("kernel_session".into(),id.into(),json!({"source":"app-server","thread":native,"observed_at":crate::types::now(),"operation_id":operation})),("session_operation".into(),operation.clone(),record),("workflow_lock".into(),id.into(),json!({"operation_id":operation,"status":"completed"}))])?;
            Ok(result)
        }
        Err(error) => {
            record["status"] = json!("unknown");
            record["error"] = json!(error.to_string());
            app.store.put_entities(&[
                ("session_operation".into(), operation.clone(), record),
                (
                    "workflow_lock".into(),
                    id.into(),
                    json!({"operation_id":operation,"status":"unknown"}),
                ),
            ])?;
            Err(error)
        }
    }
}
