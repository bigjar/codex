//! An explicit, checked native cwd migration. Sidebar assignment follows the
//! verified binding; it never substitutes for moving the runtime workspace.
use super::*;
use crate::workspace::{Scope, project_roots};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

async fn checked(app: &Workbench, id: &str, target: &str) -> Result<(Scope, Scope, Value)> {
    let thread = app
        .store
        .entity("thread", id)?
        .ok_or_else(|| anyhow::anyhow!("聊天不存在"))?;
    ensure!(
        thread["role"].is_null() && thread["archived"] != true,
        "请恢复主聊天后移动项目"
    );
    ensure!(
        thread["isolation"] != "worktree",
        "独立worktree聊天请先通过会话操作切回当前项目目录，再跨项目移动"
    );
    let from = thread["workspace_id"].as_str().unwrap_or("default");
    ensure!(from != target, "聊天已在目标项目中");
    let source = Scope::resolve(app, from, id)?;
    let destination = Scope::resolve(app, target, "")?;
    let target_project = app
        .store
        .entity("project", target)?
        .ok_or_else(|| anyhow::anyhow!("目标项目不存在"))?;
    ensure!(
        target_project["available"] != false && target_project["closed"] != true,
        "目标项目不可用"
    );
    ensure!(
        target_project["projectless"] != true,
        "不能迁入其他聊天的私有目录，请新建无项目聊天"
    );
    let source_root = PathBuf::from(
        app.store
            .entity("project", from)?
            .ok_or_else(|| anyhow::anyhow!("来源项目不存在"))?["path"]
            .as_str()
            .unwrap_or(""),
    )
    .canonicalize()?;
    super::super::workflows::idle(app, id, &source, &source_root).await?;
    let latest = app.store.runs(Some(id))?.into_iter().next();
    super::super::workflows::safe_progress(app, latest.as_ref())?;
    let mut roots = project_roots::scoped(app, from, &source.root)?;
    let target_roots = project_roots::scoped(app, target, &destination.root)?;
    ensure!(
        roots.len() == 1 && target_roots.len() == 1,
        "此入口暂只支持单目录项目；请先整理多目录授权后再移动"
    );
    roots.extend(target_roots);
    crate::workspace::ensure_idle_paths(
        app,
        &roots.iter().map(|r| r.path.as_path()).collect::<Vec<_>>(),
    )
    .await?;
    let dest = Scope {
        project: target.into(),
        thread: id.into(),
        root: destination.root,
    };
    crate::drafts::ensure_clean(app, &dest)?;
    // Drafts are scoped by project/root. Do not silently strand either version.
    for scope in [&source, &dest] {
        let draft = crate::drafts::handle(app, scope, "GET", "composer", &json!({}))?;
        ensure!(
            draft["data"]["voiceRecovery"].is_null(),
            "请先处理或清空待恢复的语音输入，再移动项目"
        );
        ensure!(
            draft["data"]["text"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty())
                && ["attachments", "plugins"]
                    .iter()
                    .all(|k| draft["data"][*k].as_array().is_none_or(Vec::is_empty)),
            "请先发送或清空聊天输入草稿，再移动项目"
        );
    }
    ensure!(
        !app.store
            .entities("schedule")?
            .iter()
            .any(|t| t["target_thread_id"] == id && t["enabled"] == true),
        "请先暂停此聊天的定时任务，再移动项目"
    );
    let basis = json!({"thread":thread,"mapping":app.store.entity("kernel_thread",id)?,"options":app.store.entity("workflow_options",id)?,"source_fingerprint":project_roots::fingerprint(app,from,&source.root)?,"target_fingerprint":project_roots::fingerprint(app,target,&dest.root)?,"source":source.root,"target":dest.root,"project_id":target,"latest":latest.as_ref().map(|r|&r["id"])});
    Ok((source, dest, basis))
}
pub(crate) async fn move_preview(app: Arc<Workbench>, id: &str, body: Value) -> Result<Value> {
    let _schedule = app.runtime.schedule_gate.acquire().await?;
    let _messages = app.message_gate.acquire().await?;
    let _gate = app.configuration_gate.acquire().await?;
    let target = body["project_id"]
        .as_str()
        .filter(|s| crate::types::valid_id(s))
        .ok_or_else(|| anyhow::anyhow!("目标项目无效"))?;
    let (from, to, basis) = checked(&app, id, target).await?;
    Ok(
        json!({"thread_id":id,"project_id":target,"from":from.project,"to":to.project,"from_root":from.root,"root":to.root,"digest":crate::types::sha(basis.to_string().as_bytes()),"files_moved":false,"native_thread_id":basis["mapping"]["id"]}),
    )
}
pub(crate) fn move_operation(app: &Workbench, id: &str, op: &str) -> Result<Value> {
    Ok(
        json!({"operation":app.store.entity("project_move_operation",op)?.filter(|v|v["thread_id"]==id).ok_or_else(||anyhow::anyhow!("项目移动操作不存在"))?}),
    )
}
async fn resume(
    connection: &Connection,
    home: &Path,
    mapping: &Value,
) -> Result<ThreadResumeResponse> {
    let result: ThreadResumeResponse = connection
        .rpc
        .call(ClientRequest::ThreadResume {
            request_id: RequestId::Integer(0),
            params: ThreadResumeParams {
                thread_id: mapping["id"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("原生会话身份缺失"))?
                    .into(),
                exclude_turns: true,
                ..Default::default()
            },
        })
        .await?;
    sessions::validate(home, mapping, &result.thread)?;
    Ok(result)
}
async fn change_native(
    app: &Workbench,
    mapping: &Value,
    destination: &Path,
    record: &mut Value,
    op: &str,
) -> Result<Value> {
    let _query = app.runtime.session_queries.acquire().await?;
    let home = sessions::home(app)?;
    let mut connection = Connection::prepare(app, &home).await?;
    let changed = async {
        sessions::read_bound(&connection.rpc, &home, mapping).await?;
        resume(&connection, &home, mapping).await?;
        connection
            .notifications
            .lock()
            .map_err(|_| anyhow::anyhow!("设置观察不可用"))?
            .clear();
        record["phase"] = json!("native_requested");
        app.store
            .put("project_move_operation", op, record.clone())?;
        let _: ThreadSettingsUpdateResponse = connection
            .rpc
            .call(ClientRequest::ThreadSettingsUpdate {
                request_id: RequestId::Integer(0),
                params: ThreadSettingsUpdateParams {
                    thread_id: mapping["id"].as_str().unwrap_or("").into(),
                    cwd: Some(destination.into()),
                    approval_policy: Some(AskForApproval::OnRequest),
                    sandbox_policy: Some(SandboxPolicy::ReadOnly {
                        network_access: false,
                    }),
                    ..Default::default()
                },
            })
            .await?;
        let settings = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let found = connection
                    .notifications
                    .lock()
                    .map_err(|_| anyhow::anyhow!("设置观察不可用"))?
                    .iter()
                    .find(|v| {
                        v["method"] == "thread/settings/updated"
                            && v["params"]["threadId"] == mapping["id"]
                            && v["params"]["threadSettings"]["cwd"]
                                .as_str()
                                .is_some_and(|p| Path::new(p) == destination)
                    })
                    .cloned();
                if let Some(value) = found {
                    return Ok::<_, anyhow::Error>(value["params"]["threadSettings"].clone());
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(|_| anyhow::anyhow!("原生工作目录设置未确认"))??;
        let observed = resume(&connection, &home, mapping).await?;
        ensure!(
            observed.cwd.as_path().canonicalize()? == destination,
            "原生设置读回工作目录不符"
        );
        record["native_settings"] = settings;
        record["phase"] = json!("native_applied");
        app.store
            .put("project_move_operation", op, record.clone())?;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let closed = connection.close().await;
    changed.and(closed)?;
    // A fresh process with no cwd override must observe the saved settings.
    let mut cold = Connection::prepare(app, &home).await?;
    let verified=async {
        let observed=resume(&cold,&home,mapping).await?;
        ensure!(observed.cwd.as_path().canonicalize()?==destination,"原生工作目录未在冷恢复中持久化");
        Ok::<_,anyhow::Error>(json!({"thread":observed.thread,"cwd":observed.cwd,"native_settings":record["native_settings"]}))
    }.await;
    let closed = cold.close().await;
    verified.and_then(|v| closed.map(|_| v))
}
pub(crate) async fn move_project(app: Arc<Workbench>, id: &str, body: Value) -> Result<Value> {
    let _schedule = app.runtime.schedule_gate.acquire().await?;
    let _messages = app.message_gate.acquire().await?;
    let _gate = app.configuration_gate.acquire().await?;
    let op = body["operation_id"]
        .as_str()
        .filter(|s| crate::types::valid_id(s))
        .ok_or_else(|| anyhow::anyhow!("操作标识无效"))?;
    let fingerprint = crate::types::sha(json!([id, body]).to_string().as_bytes());
    if let Some(prior) = app.store.entity("project_move_operation", op)? {
        ensure!(
            prior["fingerprint"] == fingerprint && prior["status"] == "completed",
            "项目移动结果未确认或参数不符，禁止重放"
        );
        return Ok(prior["result"].clone());
    }
    ensure!(body["reviewed"] == true, "移动项目需要明确确认");
    let target = body["project_id"]
        .as_str()
        .filter(|s| crate::types::valid_id(s))
        .ok_or_else(|| anyhow::anyhow!("目标项目无效"))?;
    let (_, to, basis) = checked(&app, id, target).await?;
    ensure!(
        body["digest"] == crate::types::sha(basis.to_string().as_bytes()),
        "项目移动预览已变化，请重新确认"
    );
    let mut record = json!({"id":op,"thread_id":id,"fingerprint":fingerprint,"status":"executing","from":basis["thread"]["workspace_id"],"project_id":target,"source_root":basis["source"],"target_root":to.root,"created_at":crate::types::now()});
    app.store.put_entities(&[
        ("project_move_operation".into(), op.into(), record.clone()),
        (
            "workflow_lock".into(),
            id.into(),
            json!({"operation_id":op,"status":"executing"}),
        ),
    ])?;
    let result=async {
        app.runtime.permissions.revoke(id)?;
        let observed=if basis["mapping"].is_null(){Value::Null}else{change_native(&app,&basis["mapping"],&to.root,&mut record,op).await?};
        ensure!(project_roots::fingerprint(&app,basis["thread"]["workspace_id"].as_str().unwrap_or("default"),Path::new(basis["source"].as_str().unwrap_or("")))?==basis["source_fingerprint"]&&project_roots::fingerprint(&app,target,&to.root)?==basis["target_fingerprint"],"移动期间项目目录授权已变化，结果未确认");
        let mut thread=basis["thread"].clone();thread["workspace_id"]=json!(target);thread["isolation"]=json!("shared");thread["updated_at"]=json!(crate::types::now());thread["workflow_revision"]=json!(op);
        let latest=app.store.runs(Some(id))?.into_iter().next();
        let mut options=super::super::workflows::options(&app,id,latest.as_ref())?;
        if !options.is_object(){options=json!({})}
        let permission=if options["permission_mode"]=="read-only"{"read-only"}else{"workspace-write"};
        for (key,value) in [("thread_id",json!(id)),("workspace_id",json!(target)),("workspace",json!(to.root)),("workspace_source",json!(to.root)),("isolation",json!("shared")),("full_access_approved",json!(false)),("permission_mode",json!(permission))]{options[key]=value;}
        options["permission_reset_after_run_id"]=latest.as_ref().map(|r|r["id"].clone()).unwrap_or(Value::Null);
        let mut sidebar=crate::navigation::sidebar(&app)?;
        if !sidebar["thread_projects"].is_object(){sidebar["thread_projects"]=json!({})}
        sidebar["thread_projects"][id]=json!(target);
        if let Some(sections)=sidebar["thread_sections"].as_object_mut(){sections.remove(id);}
        sidebar["revision"]=json!(sidebar["revision"].as_u64().unwrap_or(0)+1);
        let result=json!({"status":"completed","thread_id":id,"project_id":target,"workspace":to.root,"native_thread_id":basis["mapping"]["id"],"native_applied":!observed.is_null(),"operation_id":op,"files_moved":false});
        record["status"]=json!("completed");record["result"]=result.clone();record["completed_at"]=json!(crate::types::now());
        let mut records=vec![("thread".into(),id.into(),thread),("workflow_options".into(),id.into(),options),("sidebar".into(),"preferences".into(),sidebar),("project_move_operation".into(),op.into(),record.clone()),("workflow_lock".into(),id.into(),json!({"operation_id":op,"status":"completed"}))];
        if !observed.is_null(){let mut mapping=basis["mapping"].clone();mapping["workspace"]=json!(to.root);records.push(("kernel_thread".into(),id.into(),mapping));records.push(("kernel_session".into(),id.into(),json!({"source":"app-server","thread":observed["thread"],"runtime_cwd":observed["cwd"],"native_settings":observed["native_settings"],"observed_at":crate::types::now(),"operation_id":op})));}
        app.store.put_and_delete_entities(&records,&[("thread_read_state".into(),id.into())])?;
        Ok::<_,anyhow::Error>(result)
    }.await;
    match result {
        Ok(v) => Ok(v),
        Err(error) => {
            record["status"] = json!("unknown");
            record["error"] = json!(error.to_string());
            app.store.put_entities(&[
                ("project_move_operation".into(), op.into(), record),
                (
                    "workflow_lock".into(),
                    id.into(),
                    json!({"operation_id":op,"status":"unknown"}),
                ),
            ])?;
            Err(error)
        }
    }
}
