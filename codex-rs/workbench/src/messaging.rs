//! Durable, user-authorized turn inputs and per-thread queues.
use crate::{
    Workbench,
    runtime::RunContext,
    types::{RunRequest, now, sha, valid_id},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::sync::Arc;

fn thread(app: &Workbench, id: &str) -> Result<Value> {
    let t = app
        .store
        .entity("thread", id)?
        .ok_or_else(|| anyhow::anyhow!("会话不存在"))?;
    ensure!(
        t["role"].is_null() && t["archived"] != true,
        "会话不可接收用户消息"
    );
    let p = app
        .store
        .entity("project", t["workspace_id"].as_str().unwrap_or(""))?
        .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
    ensure!(p["closed"] != true, "项目已关闭");
    Ok(t)
}
pub fn listing(app: &Workbench, id: &str) -> Result<Value> {
    thread(app, id)?;
    Ok(
        json!({"messages":app.store.entities("user_input")?.into_iter().filter(|m|m["thread_id"]==id).collect::<Vec<_>>(),"control":app.store.entity("queue_control",id)?}),
    )
}
pub async fn handle(
    app: Arc<Workbench>,
    id: &str,
    method: &str,
    parts: &[&str],
    body: Value,
) -> Result<Value> {
    let _gate = app.message_gate.acquire().await?;
    let _configuration = if method == "POST"
        && parts.is_empty()
        && ["expected_workspace", "expected_project_fingerprint"]
            .iter()
            .any(|key| body.get(*key).is_some_and(|value| !value.is_null()))
    {
        Some(app.configuration_gate.acquire().await?)
    } else {
        None
    };
    thread(&app, id)?;
    if method == "GET" && parts.is_empty() {
        return listing(&app, id);
    }
    if method == "POST" && parts == ["reorder"] {
        let order = body["items"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("队列顺序无效"))?;
        let current = app
            .store
            .entities("user_input")?
            .into_iter()
            .filter(|m| m["thread_id"] == id && m["status"] == "pending")
            .collect::<Vec<_>>();
        ensure!(order.len() == current.len(), "队列版本已变化，请刷新");
        let mut seen = std::collections::HashSet::new();
        for value in order {
            let key = value["id"].as_str().unwrap_or("");
            let saved = current
                .iter()
                .find(|m| m["id"] == key)
                .ok_or_else(|| anyhow::anyhow!("队列版本已变化，请刷新"))?;
            ensure!(
                seen.insert(key) && saved["revision"] == value["revision"],
                "队列版本已变化，请刷新"
            );
        }
        let mut updates = Vec::new();
        for (index, value) in order.iter().enumerate() {
            let key = value["id"].as_str().unwrap_or("");
            let mut saved = current
                .iter()
                .find(|m| m["id"] == key)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("队列版本已变化"))?;
            saved["order"] = json!(index * 10 + 10);
            saved["revision"] = json!(saved["revision"].as_u64().unwrap_or(0) + 1);
            updates.push((key.to_string(), saved));
        }
        app.store.put_batch("user_input", &updates)?;
        return listing(&app, id);
    }
    if method == "POST" && parts == ["resume"] {
        app.store
            .put("queue_control", id, json!({"paused":false}))?;
        app.runtime.events.publish_domain("queue_changed", Some(id));
        return listing(&app, id);
    }
    if method == "POST" && parts.is_empty() {
        let key = body["input_id"]
            .as_str()
            .filter(|v| valid_id(v))
            .ok_or_else(|| anyhow::anyhow!("输入标识无效"))?;
        let text = body["text"]
            .as_str()
            .filter(|v| v.len() <= 240000)
            .ok_or_else(|| anyhow::anyhow!("请输入有效的补充要求"))?;
        let attachments = crate::attachments::refs(&body["attachments"])?;
        ensure!(
            !text.trim().is_empty() || !attachments.is_empty(),
            "请输入内容或添加附件"
        );
        let mode = body["mode"].as_str().unwrap_or("queue");
        ensure!(matches!(mode, "queue" | "steer"), "消息模式无效");
        let mut identity = json!([id, text, mode, body["run_id"]]);
        if !attachments.is_empty() {
            identity
                .as_array_mut()
                .ok_or_else(|| anyhow::anyhow!("输入标识无效"))?
                .push(json!(attachments));
        }
        if ["expected_workspace", "expected_project_fingerprint"]
            .iter()
            .any(|key| body.get(*key).is_some_and(|value| !value.is_null()))
        {
            identity.as_array_mut().ok_or_else(||anyhow::anyhow!("输入标识无效"))?.push(json!({"expected_workspace":body["expected_workspace"],"expected_project_fingerprint":body["expected_project_fingerprint"]}));
        }
        let fingerprint = sha(identity.to_string().as_bytes());
        if let Some(existing) = app.store.entity("user_input", key)? {
            ensure!(
                existing["fingerprint"] == fingerprint,
                "相同输入标识的内容不一致"
            );
            return Ok(existing);
        }
        let run_id = body["run_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("缺少绑定运行"))?;
        let run = app.store.run(run_id)?;
        let mut request: RunRequest = serde_json::from_value(run["request"].clone())?;
        let scope = crate::workspace::Scope::resolve(&app, &request.workspace_id, id)?;
        crate::workspace::project_roots::check_reviewed_scope(&app, &scope, &body)?;
        // A queued input is a new user submission. Only its own explicit review
        // fences persist; the previous turn's one-shot constraints are not defaults.
        request.expected_workspace = body["expected_workspace"].as_str().map(str::to_owned);
        request.expected_project_fingerprint = body["expected_project_fingerprint"]
            .as_str()
            .map(str::to_owned);
        let model = app.model.lock().await.clone();
        crate::attachments::for_run(&app, &request, &attachments, model.supports_images)?;
        ensure!(
            run["thread_id"] == id && run["request"]["role"].is_null(),
            "运行不属于当前聊天"
        );
        ensure!(
            app.store
                .runs(Some(id))?
                .first()
                .is_some_and(|latest| latest["id"] == run_id),
            "运行已变化，请重新连接当前聊天再发送"
        );
        ensure!(
            app.store
                .entities("user_input")?
                .iter()
                .filter(|m| m["thread_id"] == id
                    && matches!(
                        m["status"].as_str(),
                        Some("pending" | "sending" | "delivering" | "unknown" | "rejected")
                    ))
                .count()
                < 32,
            "队列最多32条，请先处理已有消息"
        );
        let order = app
            .store
            .entities("user_input")?
            .iter()
            .filter(|m| m["thread_id"] == id)
            .filter_map(|m| m["order"].as_u64())
            .max()
            .unwrap_or(0)
            + 1;
        let mut item = json!({"id":key,"thread_id":id,"fingerprint":fingerprint,"text":text,"mode":mode,"base_run_id":run_id,"request":request,"root":run["request"]["workspace"],"order":order,"revision":0,"created_at":now(),"status":if mode=="queue"{"pending"}else{"delivering"}});
        item["attachments"] = json!(attachments);
        if mode == "queue" {
            if !matches!(
                run["status"].as_str(),
                Some("running" | "waiting" | "completed")
            ) {
                app.store.put(
                    "queue_control",
                    id,
                    json!({"paused":true,"reason":"前一轮未成功结束，请核对后恢复队列"}),
                )?;
            }
            app.store.put("user_input", key, item.clone())?;
            app.runtime.events.publish_domain("queue_changed", Some(id));
            return Ok(item);
        }
        let ctx = { app.runtime.active.lock().await.get(run_id).cloned() }
            .ok_or_else(|| anyhow::anyhow!("运行已结束，请将消息排队"))?;
        app.store.put("user_input", key, item.clone())?;
        #[cfg(feature = "app-server")]
        let outcome = crate::runtime::steer(&ctx, text, &attachments).await;
        #[cfg(not(feature = "app-server"))]
        let outcome: Result<bool> = Err(anyhow::anyhow!("当前构建无内嵌内核"));
        if !matches!(outcome, Ok(false))
            && let Some(receipt) = &mut ctx.progress.lock().await.delivery_check
        {
            receipt.clear();
        }
        match outcome {
            Ok(true) => {
                item["status"] = json!("accepted");
                let _ = ctx
                    .emit(json!({"kind":"user_input","input_id":key,"text":text,"attachments":attachments,"thread_id":id}));
            }
            Ok(false) => {
                item["status"] = json!("rejected");
                item["error"] = json!("当前回合已结束或仍在初始化，请将消息排队");
            }
            Err(error) => {
                item["status"] = json!("unknown");
                item["error"] = json!(format!("补充指令未确认，不自动重发：{error}"));
            }
        }
        item["revision"] = json!(item["revision"].as_u64().unwrap_or(0) + 1);
        app.store.put("user_input", key, item.clone())?;
        app.runtime.events.publish_domain("queue_changed", Some(id));
        return Ok(item);
    }
    let key = parts
        .first()
        .ok_or_else(|| anyhow::anyhow!("缺少消息标识"))?;
    let mut item = app
        .store
        .entity("user_input", key)?
        .ok_or_else(|| anyhow::anyhow!("队列消息不存在"))?;
    ensure!(item["thread_id"] == id, "消息不属于当前聊天");
    ensure!(
        item["status"] == "pending" || item["status"] == "rejected",
        "消息已发送或结果未确认，不能修改或重发"
    );
    ensure!(
        item["revision"] == body["revision"],
        "队列版本已变化，请刷新"
    );
    if method == "DELETE" {
        item["status"] = json!("deleted");
    } else if method == "PATCH" {
        if let Some(text) = body["text"].as_str() {
            ensure!(text.len() <= 240000, "消息内容无效");
            item["text"] = json!(text);
        }
        if body.get("attachments").is_some() {
            item["attachments"] = json!(crate::attachments::refs(&body["attachments"])?);
        }
        let attachments = crate::attachments::refs(&item["attachments"])?;
        ensure!(
            !item["text"].as_str().unwrap_or("").trim().is_empty() || !attachments.is_empty(),
            "请输入内容或添加附件"
        );
        let request: RunRequest = serde_json::from_value(item["request"].clone())?;
        crate::attachments::for_run(
            &app,
            &request,
            &attachments,
            app.model.lock().await.supports_images,
        )?;
        if let Some(order) = body["order"].as_u64() {
            ensure!(order < 1_000_000_000, "队列顺序无效");
            item["order"] = json!(order);
        }
    } else {
        anyhow::bail!("队列接口不存在");
    }
    item["revision"] = json!(item["revision"].as_u64().unwrap_or(0) + 1);
    app.store.put("user_input", key, item.clone())?;
    Ok(item)
}
pub async fn finished(ctx: &RunContext) -> Result<()> {
    let _gate = ctx.app.message_gate.acquire().await?;
    let run = ctx.app.store.run(&ctx.rid)?;
    for mut item in ctx.app.store.entities("user_input")? {
        if item["base_run_id"] == ctx.rid && item["status"] == "delivering" {
            item["status"] = json!("unknown");
            item["error"] = json!("运行结束前补充输入未确认，不自动重发");
            let key = item["id"].as_str().unwrap_or("").to_string();
            ctx.app.store.put("user_input", &key, item.clone())?;
        }

        if item["run_id"] == ctx.rid && item["status"] == "sent" {
            item["status"] = json!("finished");
            item["revision"] = json!(item["revision"].as_u64().unwrap_or(0) + 1);
            let key = item["id"].as_str().unwrap_or("").to_string();
            ctx.app.store.put("user_input", &key, item)?;
        }
    }
    if run["status"] != "completed" {
        ctx.app.store.put(
            "queue_control",
            &ctx.request.thread_id,
            json!({"paused":true,"reason":"前一轮未成功结束，请核对后恢复队列"}),
        )?;
    }
    Ok(())
}
pub async fn dispatch(app: &Arc<Workbench>) -> Result<()> {
    let _gate = app.message_gate.acquire().await?;
    let mut inputs = app.store.entities("user_input")?;
    inputs.sort_by_key(|m| m["order"].as_u64().unwrap_or(0));
    let mut seen = std::collections::HashSet::new();
    for mut item in inputs
        .into_iter()
        .filter(|m| m["mode"] == "queue" && m["status"] == "pending")
    {
        let id = item["thread_id"].as_str().unwrap_or("").to_string();
        if !seen.insert(id.clone()) {
            continue;
        }
        if app
            .store
            .entity("queue_control", &id)?
            .is_some_and(|c| c["paused"] == true)
        {
            continue;
        }
        if app
            .runtime
            .active
            .lock()
            .await
            .values()
            .any(|ctx| ctx.request.thread_id == id)
        {
            continue;
        }
        let runs = app.store.runs(Some(&id))?;
        if runs
            .iter()
            .any(|r| matches!(r["status"].as_str(), Some("running" | "waiting")))
        {
            continue;
        }
        let key = item["id"].as_str().unwrap_or("").to_string();
        let attempt = async {
            thread(app, &id)?;
            let scope = crate::workspace::Scope::resolve(
                app,
                item["request"]["workspace_id"].as_str().unwrap_or(""),
                &id,
            )?;
            ensure!(
                item["root"].as_str() == scope.root.to_str(),
                "工作目录已变化，队列暂停"
            );
            let mut request: RunRequest = serde_json::from_value(item["request"].clone())?;
            // A queued user message is a new conversation turn, including when
            // queued during a model-free App operation or context maintenance.
            request.operation = None;
            request.prompt = item["text"].as_str().unwrap_or("").into();
            request.attachments = crate::attachments::refs(&item["attachments"])?;
            request.client_request_id = Some(format!("queue-{key}"));
            item["status"] = json!("sending");
            item["revision"] = json!(item["revision"].as_u64().unwrap_or(0) + 1);
            app.store.put("user_input", &key, item.clone())?;
            app.start_run(request, None).await
        }
        .await;
        match attempt {
            Ok(rid) => {
                item["status"] = json!("sent");
                item["run_id"] = json!(rid);
            }
            Err(error) => {
                let started = app
                    .store
                    .entity("run_request", &format!("queue-{key}"))?
                    .is_some();
                item["status"] = json!(if started { "unknown" } else { "pending" });
                item["error"] = json!(error.to_string());
                app.store.put(
                    "queue_control",
                    &id,
                    json!({"paused":true,"reason":error.to_string()}),
                )?;
            }
        }
        item["revision"] = json!(item["revision"].as_u64().unwrap_or(0) + 1);
        app.store.put("user_input", &key, item)?;
    }
    Ok(())
}
pub async fn worker(app: Arc<Workbench>) {
    loop {
        let notified = app.runtime.events.queue_notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let _ = dispatch(&app).await;
        tokio::select! {
            _ = notified => {}
            _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}
        }
    }
}
