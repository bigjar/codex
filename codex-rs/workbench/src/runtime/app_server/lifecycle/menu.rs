use super::*;

fn basis(app: &Workbench, id: &str) -> Result<Value> {
    let latest = app.store.runs(Some(id))?.into_iter().next();
    Ok(
        json!({"mapping":app.store.entity("kernel_thread",id)?,"latest":latest.map(|r|json!([r["id"],r["status"]]))}),
    )
}
pub(crate) fn read_state(app: &Workbench, id: &str) -> Result<Value> {
    let cached = app
        .store
        .entity("thread_read_state", id)?
        .unwrap_or(Value::Null);
    Ok(
        json!({"read_state":cached["read_state"],"available":cached["read_state"].is_object(),"reason":cached["reason"]}),
    )
}

/// No notification replay: read receipts are acquired from the bound official
/// store, serialized with explicit marks. A new run invalidates the cache.
pub(crate) async fn refresh_read_states(
    app: &Arc<Workbench>,
    ids: &[String],
    force: bool,
) -> Result<()> {
    let mut selected = Vec::new();
    for id in ids {
        if app.store.entity("thread", id)?.is_none() {
            continue;
        }
        let current = basis(app, id)?;
        if current["mapping"].is_null() {
            continue;
        }
        if force
            || app
                .store
                .entity("thread_read_state", id)?
                .is_none_or(|v| v["basis"] != current)
        {
            selected.push(id.clone());
        }
    }
    if selected.is_empty() {
        return Ok(());
    }
    let _query = app.runtime.session_queries.acquire().await?;
    let setup = async {
        let home = sessions::home(app)?;
        let connection = Connection::open_pooled(app, &home, None).await?;
        Ok::<_, anyhow::Error>((home, connection))
    }
    .await;
    let (home, connection) = match setup {
        Ok(value) => value,
        Err(error) => {
            if force {
                return Err(error);
            }
            for id in selected {
                if app.store.entity("thread", &id)?.is_some() {
                    app.store.put("thread_read_state",&id,json!({"thread_id":id,"basis":basis(app,&id)?,"read_state":null,"reason":error.to_string(),"observed_at":crate::types::now()}))?;
                }
            }
            return Ok(());
        }
    };
    let mut all_ok = true;
    for id in selected {
        // A delete/mark may have completed while waiting for the query permit.
        if app.store.entity("thread", &id)?.is_none() {
            continue;
        }
        let current = basis(app, &id)?;
        if !force
            && app
                .store
                .entity("thread_read_state", &id)?
                .is_some_and(|v| v["basis"] == current)
        {
            continue;
        }
        let result = async {
            let native = sessions::read_bound(&connection.rpc, &home, &current["mapping"]).await?;
            let response: ThreadReadResponse = connection
                .rpc
                .call(ClientRequest::ThreadRead {
                    request_id: RequestId::Integer(0),
                    params: ThreadReadParams {
                        thread_id: native.id,
                        include_turns: false,
                    },
                })
                .await?;
            Ok::<_, anyhow::Error>(response.read_state)
        }
        .await;
        let value = match result {
            Ok(state) => {
                json!({"thread_id":id,"basis":current,"read_state":state,"observed_at":crate::types::now()})
            }
            Err(error) => {
                all_ok = false;
                json!({"thread_id":id,"basis":current,"read_state":null,"reason":error.to_string(),"observed_at":crate::types::now()})
            }
        };
        app.store.put("thread_read_state", &id, value)?;
    }
    let closed = connection.release(app, all_ok).await;
    if force {
        closed
    } else {
        if let Err(error) = closed {
            eprintln!("optional read-state connection cleanup failed: {error}");
        }
        Ok(())
    }
}

pub(crate) async fn update_read_state(app: Arc<Workbench>, id: &str, body: Value) -> Result<Value> {
    let _gate = app.configuration_gate.acquire().await?;
    ensure!(app.store.entity("thread", id)?.is_some(), "聊天不存在");
    let operation = body["operation_id"]
        .as_str()
        .filter(|s| crate::types::valid_id(s))
        .ok_or_else(|| anyhow::anyhow!("操作标识无效"))?;
    let mark = match body["operation"].as_str() {
        Some("read") => ThreadReadStateOperation::Read,
        Some("unread") => ThreadReadStateOperation::Unread,
        _ => anyhow::bail!("读态操作无效"),
    };
    let revision = body["expected_revision"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 512)
        .ok_or_else(|| anyhow::anyhow!("缺少已观察的读态版本"))?;
    let fingerprint = crate::types::sha(json!([id, body]).to_string().as_bytes());
    if let Some(prior) = app.store.entity("thread_read_operation", operation)? {
        ensure!(
            prior["fingerprint"] == fingerprint && prior["status"] == "completed",
            "读态操作结果未确认或参数不符，禁止重放"
        );
        refresh_read_states(&app, &[id.into()], true).await?;
        let mut result = read_state(&app, id)?;
        result["replayed"] = json!(true);
        return Ok(result);
    }
    let mapping = app
        .store
        .entity("kernel_thread", id)?
        .ok_or_else(|| anyhow::anyhow!("聊天尚无官方持久会话，读态不可用"))?;
    let _query = app.runtime.session_queries.acquire().await?;
    let home = sessions::home(&app)?;
    let mut connection = Connection::open(&app, &home, None).await?;
    let native = sessions::read_bound(&connection.rpc, &home, &mapping).await?;
    let mut record =
        json!({"id":operation,"thread_id":id,"fingerprint":fingerprint,"status":"executing"});
    app.store
        .put("thread_read_operation", operation, record.clone())?;
    let result = connection
        .rpc
        .call::<ThreadReadStateUpdateResponse>(ClientRequest::ThreadReadStateUpdate {
            request_id: RequestId::Integer(0),
            params: ThreadReadStateUpdateParams {
                thread_id: native.id,
                operation: mark,
                expected_revision: revision.into(),
            },
        })
        .await;
    let closed = connection.close().await;
    match result.and_then(|value| closed.map(|_| value)) {
        Ok(value) => {
            record["status"] = json!("completed");
            app.store.put_entities(&[("thread_read_operation".into(),operation.into(),record),("thread_read_state".into(),id.into(),json!({"thread_id":id,"basis":basis(&app,id)?,"read_state":value.read_state,"observed_at":crate::types::now()}))])?;
            read_state(&app, id)
        }
        Err(error) => {
            record["status"] = json!("unknown");
            record["error"] = json!(error.to_string());
            app.store.put_entities(&[("thread_read_operation".into(),operation.into(),record),("thread_read_state".into(),id.into(),json!({"thread_id":id,"basis":null,"read_state":null,"reason":"读态写入未确认，请刷新"}))])?;
            // The UI must acquire a new receipt and require another user action.
            anyhow::bail!("读态版本冲突或结果未确认，请刷新后重新操作：{error}")
        }
    }
}

async fn idle(app: &Workbench, id: &str) -> Result<()> {
    super::super::workflows::ensure_ready(app, id)?;
    ensure!(app.store.entity("thread", id)?.is_some(), "聊天不存在");
    ensure!(!app.store.thread_busy(id)?, "聊天正在运行或等待输入");
    ensure!(
        !app.runtime
            .active
            .lock()
            .await
            .values()
            .any(|c| c.request.thread_id == id),
        "请等待聊天收尾"
    );
    let jobs: Vec<_> = app.runtime.jobs.lock().await.values().cloned().collect();
    for job in jobs {
        if job.ctx.request.thread_id == id {
            ensure!(job.result.lock().await.is_some(), "请等待聊天后台命令结束");
        }
    }
    Ok(())
}
fn deletion_basis(app: &Workbench, id: &str) -> Result<Value> {
    let thread = app
        .store
        .entity("thread", id)?
        .ok_or_else(|| anyhow::anyhow!("聊天不存在"))?;
    let history = app.store.thread_delete_basis(id)?;
    let members: Vec<String> = serde_json::from_value(history["thread_ids"].clone())?;
    let mappings: Vec<_> = members
        .iter()
        .map(|id| Ok(json!({"thread_id":id,"mapping":app.store.entity("kernel_thread",id)?})))
        .collect::<Result<_>>()?;
    let agents: Vec<_> = app
        .store
        .entities("kernel_agent")?
        .into_iter()
        .filter(|v| {
            v["thread_id"]
                .as_str()
                .is_some_and(|id| members.iter().any(|x| x == id))
        })
        .map(|v| v["id"].clone())
        .collect();
    let schedules: Vec<_> = app
        .store
        .entities("schedule")?
        .into_iter()
        .filter(|v| {
            v["target_thread_id"]
                .as_str()
                .is_some_and(|id| members.iter().any(|x| x == id))
        })
        .map(|v| v["id"].clone())
        .collect();
    let inputs: Vec<_> = app
        .store
        .entities("user_input")?
        .into_iter()
        .filter(|v| {
            v["thread_id"]
                .as_str()
                .is_some_and(|id| members.iter().any(|x| x == id))
        })
        .map(|v| v["id"].clone())
        .collect();
    Ok(
        json!({"thread":thread,"mapping":app.store.entity("kernel_thread",id)?,"mappings":mappings,"native_agents":agents,"schedules":schedules,"inputs":inputs,"history":history}),
    )
}
pub(crate) fn delete_operation(app: &Workbench, id: &str, operation: &str) -> Result<Value> {
    let record = app
        .store
        .entity("thread_delete_operation", operation)?
        .filter(|v| v["thread_id"] == id)
        .ok_or_else(|| anyhow::anyhow!("删除操作不存在"))?;
    Ok(json!({"operation":record}))
}
pub(crate) async fn delete_preview(app: Arc<Workbench>, id: &str) -> Result<Value> {
    let _schedule = app.runtime.schedule_gate.acquire().await?;
    let _messages = app.message_gate.acquire().await?;
    let _gate = app.configuration_gate.acquire().await?;
    idle(&app, id).await?;
    let value = deletion_basis(&app, id)?;
    for member in value["history"]["thread_ids"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(member) = member.as_str() {
            idle(&app, member).await?;
        }
    }
    Ok(
        json!({"thread_id":id,"title":value["thread"]["title"],"native_thread_id":value["mapping"]["id"],"digest":crate::types::sha(value.to_string().as_bytes()),"child_threads":value["history"]["thread_ids"].as_array().map(Vec::len).unwrap_or(1)-1,"native_agent_threads":value["native_agents"].as_array().map(Vec::len).unwrap_or(0),"scheduled_tasks":value["schedules"].as_array().map(Vec::len).unwrap_or(0),"queued_inputs":value["inputs"].as_array().map(Vec::len).unwrap_or(0),"shared_history_runs":value["history"]["shared_runs"].as_array().map(Vec::len).unwrap_or(0),"deleted_runs":value["history"]["purge_runs"].as_array().map(Vec::len).unwrap_or(0),"files_deleted":false}),
    )
}
pub(crate) async fn delete_thread(app: Arc<Workbench>, id: &str, body: Value) -> Result<Value> {
    let _schedule = app.runtime.schedule_gate.acquire().await?;
    let _messages = app.message_gate.acquire().await?;
    let _gate = app.configuration_gate.acquire().await?;
    let operation = body["operation_id"]
        .as_str()
        .filter(|s| crate::types::valid_id(s))
        .ok_or_else(|| anyhow::anyhow!("操作标识无效"))?;
    let fingerprint = crate::types::sha(json!([id, body]).to_string().as_bytes());
    if let Some(record) = app.store.entity("thread_delete_operation", operation)? {
        ensure!(
            record["fingerprint"] == fingerprint && record["status"] == "completed",
            "删除结果未确认或参数不符，禁止重放"
        );
        return Ok(record["result"].clone());
    }
    ensure!(body["reviewed"] == true, "永久删除需要明确确认");
    idle(&app, id).await?;
    let value = deletion_basis(&app, id)?;
    for member in value["history"]["thread_ids"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(member) = member.as_str() {
            idle(&app, member).await?;
        }
    }
    ensure!(
        body["digest"] == crate::types::sha(value.to_string().as_bytes()),
        "删除预览已变化，请刷新后重新确认"
    );
    let mut record = json!({"id":operation,"thread_id":id,"fingerprint":fingerprint,"status":"executing","created_at":crate::types::now()});
    app.store.put_entities(&[
        (
            "thread_delete_operation".into(),
            operation.into(),
            record.clone(),
        ),
        (
            "workflow_lock".into(),
            id.into(),
            json!({"operation_id":operation,"status":"executing"}),
        ),
    ])?;
    let result=async {
        for member in value["history"]["thread_ids"].as_array().into_iter().flatten(){if let Some(member)=member.as_str(){app.runtime.permissions.revoke(member)?;}}
        if value["mappings"].as_array().into_iter().flatten().any(|v|!v["mapping"].is_null()){
            let _query=app.runtime.session_queries.acquire().await?;
            let home=sessions::home(&app)?;let mut connection=Connection::open(&app,&home,None).await?;
            let outcome=async{
                let mut seen=std::collections::HashSet::new();
                for member in value["mappings"].as_array().into_iter().flatten().rev(){
                    let mapping=&member["mapping"];
                    if mapping.is_null()||!seen.insert(mapping["id"].clone().to_string()){continue}
                    let native=sessions::read_bound(&connection.rpc,&home,mapping).await?;
                    let _:ThreadDeleteResponse=connection.rpc.call(ClientRequest::ThreadDelete{request_id:RequestId::Integer(0),params:ThreadDeleteParams{thread_id:native.id}}).await?;
                }
                Ok::<_,anyhow::Error>(())
            }.await;
            let closed=connection.close().await;outcome.and(closed)?;
        }
        let result=json!({"deleted":true,"thread_id":id,"operation_id":operation,"native_applied":value["mappings"].as_array().into_iter().flatten().any(|v|!v["mapping"].is_null())});
        record["status"]=json!("completed");record["result"]=result.clone();
        app.store.finish_thread_delete(id,operation,record.clone())?;
        Ok::<_,anyhow::Error>(result)
    }.await;
    match result {
        Ok(value) => Ok(value),
        Err(error) => {
            record["status"] = json!("unknown");
            record["error"] = json!(error.to_string());
            app.store.put_entities(&[
                ("thread_delete_operation".into(), operation.into(), record),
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
