//! Product policy/evidence stays in the parent; only the owned child can call back.
use super::{Control, NativeCall, RunContext};
use anyhow::{Result, ensure};
use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
};
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) async fn callback(
    State(app): State<Arc<crate::Workbench>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> std::result::Result<Json<Value>, crate::api::ApiError> {
    let hook = app.runtime.hook_models.lock().await.get(&id).cloned();
    let ctx = if let Some(scope) = hook {
        scope.ctx.clone()
    } else {
        app.runtime
            .active
            .lock()
            .await
            .get(&id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("运行不存在"))?
    };
    let control = ctx
        .control
        .lock()
        .await
        .clone()
        .ok_or_else(|| anyhow::anyhow!("app-server 未绑定"))?;
    let provided = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    ensure_auth(provided, &control.token)?;
    if matches!(
        body["action"].as_str(),
        Some("native_shutdown" | "native_shutdown_done")
    ) {
        if !control.native_hooks || crate::plugin_hooks::models::is_scope(&ctx) {
            return Err(anyhow::anyhow!("非原生宿主不能请求关闭检查").into());
        }
        if body["action"] == "native_shutdown" {
            let close = tokio::select! {_=control.shutdown_requested.cancelled()=>true,_=tokio::time::sleep(std::time::Duration::from_secs(5))=>false};
            return Ok(Json(json!({"accepted":true,"result":{"close":close}})));
        }
        *control.shutdown_error.lock().await = body["error"].as_str().map(str::to_owned);
        control.shutdown_finished.cancel();
        return Ok(Json(json!({"accepted":true,"result":{}})));
    }
    if body["action"] == "native_hook" {
        let result = async {
            ensure!(
                !crate::plugin_hooks::models::is_scope(&ctx),
                "检查agent不能运行原生hooks"
            );
            let thread = body["thread_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("缺少原生会话身份"))?;
            let root = control.root.lock().await.clone();
            let scope = if thread == root {
                ctx.clone()
            } else {
                let agent = ctx
                    .app
                    .store
                    .entity("kernel_agent", thread)?
                    .ok_or_else(|| anyhow::anyhow!("子会话尚未登记"))?;
                ensure!(agent["run_id"] == ctx.rid, "子会话不属于本轮");
                control
                    .scope(
                        &ctx,
                        thread,
                        body["event"]["turn_id"].as_str().unwrap_or("native-hooks"),
                    )
                    .await
            };
            crate::plugin_hooks::native::execute(&scope, &body).await
        }
        .await;
        return Ok(Json(
            json!({"accepted":true,"result":result.unwrap_or_else(|e|json!({"error":e.to_string()}))}),
        ));
    }
    if crate::plugin_hooks::models::is_scope(&ctx)
        && matches!(body["action"].as_str(), Some("skill_list" | "skill_read"))
    {
        if body["action"] != "skill_list" {
            ctx.cancel.cancel();
            return Err(anyhow::anyhow!("检查agent不能注入技能").into());
        }
        return Ok(Json(json!({"accepted":true,"result":{"skills":[]}})));
    }
    if matches!(body["action"].as_str(), Some("skill_list" | "skill_read")) {
        let result = skill_resource(&ctx, &control, &body).await;
        return match result {
            Ok(result) => Ok(Json(json!({"accepted":true,"result":result}))),
            Err(error) => {
                *ctx.limit_reason.lock().await = Some(error.to_string());
                ctx.run_cancel.cancel();
                Ok(Json(json!({"accepted":false})))
            }
        };
    }
    let result = handle_callback(&ctx, &control, body).await;
    if let Err(error) = &result {
        if crate::plugin_hooks::models::is_scope(&ctx) {
            ctx.cancel.cancel();
        } else {
            *ctx.limit_reason.lock().await = Some(error.to_string());
            ctx.run_cancel.cancel();
        }
        // A known host rejection stops the run while allowing core to drain.
        return Ok(Json(json!({"accepted":false})));
    }
    result?;
    Ok(Json(json!({"accepted":true})))
}

async fn skill_resource(
    owner: &Arc<RunContext>,
    control: &Arc<Control>,
    body: &Value,
) -> Result<Value> {
    let turn = body["turn_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少技能回合身份"))?;
    let receipt = owner
        .app
        .store
        .entity("kernel_skill_turn", &format!("{}:{turn}", owner.rid))?;
    let ctx = if let Some(receipt) = receipt {
        control
            .scope(
                owner,
                receipt["thread_id"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("技能会话身份缺失"))?,
                turn,
            )
            .await
    } else {
        ensure!(body["action"] == "skill_list", "技能回合不在当前运行");
        owner.clone()
    };
    ensure!(!ctx.cancel.is_cancelled(), "运行已停止");
    if body["action"] == "skill_list" {
        let current = crate::integrations::skills(&ctx.app, &ctx.request.workspace_id).await?;
        let skills: Vec<_> = ctx.capabilities["skills"].as_array().into_iter().flatten()
            .filter(|item| item["enabled"] == true && current.iter().any(|now| now["id"] == item["id"] && now["enabled"] == true && now["content"] == item["content"]))
            .map(|item| json!({"id":item["id"],"name":item["name"],"description":item["description"]})).collect();
        return Ok(json!({"skills":skills}));
    }
    let name = body["name"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少技能身份"))?;
    let call = crate::types::id("skill-injection");
    let mut args = json!({"name":name});
    if let Some(resource) = body.get("resource") {
        ensure!(resource.is_string(), "技能资源路径无效");
        args["resource"] = resource.clone();
    }
    let output = crate::tools::dispatch(ctx.clone(), "wb_skill", args, &call, None).await?;
    ensure!(output["ok"] != false, "技能内容或授权已变化");
    ctx.emit(json!({"kind":"skill_injected","call_id":call,"skill_id":name,"native_turn_id":body["turn_id"],"source":"official-skills-extension"}))?;
    Ok(output["result"].clone())
}
fn ensure_auth(provided: &str, expected: &str) -> Result<()> {
    ensure!(
        provided.len() == expected.len()
            && provided
                .bytes()
                .zip(expected.bytes())
                .fold(0u8, |diff, (a, b)| diff | (a ^ b))
                == 0,
        "app-server 回调凭据无效"
    );
    Ok(())
}

async fn handle_callback(
    owner: &Arc<RunContext>,
    control: &Arc<Control>,
    body: Value,
) -> Result<()> {
    let thread = body["thread_id"].as_str().unwrap_or("");
    let agent = body["agent_id"].as_str().map(str::to_owned);
    let ctx = if let Some(agent) = agent {
        owner.for_agent(agent, owner.cancel.child_token())
    } else {
        owner.clone()
    };
    let original = body["call_id"].as_str().unwrap_or("");
    let call = ctx.agent_id.as_ref().map_or_else(
        || original.to_owned(),
        |agent| format!("agent:{agent}:{original}"),
    );
    let name = body["tool"].as_str().unwrap_or("");
    match body["action"].as_str().unwrap_or("") {
        "configured" => {
            ctx.emit(json!({"kind":"local_memory_config_resolved","effective":body["effective"],"home":body["home"],"sqlite_home":body["sqlite_home"]}))?;
        }
        "thread_start" => {
            ctx.app.store.put("kernel_hook_thread",&format!("{}:{thread}",ctx.rid),json!({"run_id":ctx.rid,"thread_id":thread,"session_id":body["session_id"],"native_hooks":body["native_hooks"]}))?;
            if ctx.agent_id.is_some() && !crate::plugin_hooks::models::is_scope(&ctx) {
                ctx.app.store.put("kernel_agent",thread,json!({"id":thread,"run_id":ctx.rid,"thread_id":ctx.request.thread_id,"source":body["source"],"native_hooks":body["native_hooks"]}))?;
            }
        }
        "skill_turn" => {
            if crate::plugin_hooks::models::is_scope(&ctx) {
                return Ok(());
            }
            let turn = body["turn_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("缺少技能回合身份"))?;
            ctx.app.store.put(
                "kernel_skill_turn",
                &format!("{}:{turn}", ctx.rid),
                json!({"thread_id":thread,"turn_id":turn,"agent_id":ctx.agent_id}),
            )?;
        }
        "fatal" => {
            let _ = control.failures.send(
                body["error"]
                    .as_str()
                    .unwrap_or("app-server 内核扩展失败")
                    .to_owned(),
            );
        }
        "dynamic_abort" => {
            abort_turn(control, thread, body["turn_id"].as_str().unwrap_or("")).await
        }
        "tool_start" => {
            ensure!(
                !crate::plugin_hooks::models::is_scope(&ctx),
                "检查agent不能调用原生控制工具"
            );
            let args = body["arguments"].clone();
            ctx.app
                .store
                .call_start(&ctx.rid, &call, name, &args, None)?;
            ctx.app.store.call_phase(&ctx.rid, &call, "executing")?;
            ctx.emit(json!({"kind":"tool_call","call_id":call,"tool":name,"arguments":args,"summary":name,"requires_approval":false}))?;
            control.native.lock().await.insert(
                call,
                NativeCall {
                    args: args.clone(),
                    response: None,
                },
            );
            if name == "update_plan" {
                crate::interaction_tools::plan(args, false)?;
            } else if name == "request_user_input" && ctx.agent_id.is_none() {
                crate::interaction_tools::questions(args["questions"].clone())?;
            }
        }
        "tool_finish" => {
            let entry = control.native.lock().await.remove(&call);
            let entry = match entry {
                Some(entry) => entry,
                None => {
                    ctx.app
                        .store
                        .call_start(&ctx.rid, &call, name, &Value::Null, None)?;
                    NativeCall {
                        args: Value::Null,
                        response: None,
                    }
                }
            };
            let success = body["success"] == true && !ctx.cancel.is_cancelled();
            let value = if success && name == "update_plan" {
                crate::interaction_tools::save_plan(
                    &ctx,
                    &crate::interaction_tools::plan(entry.args.clone(), false)?,
                )?
            } else if success && name == "request_user_input" {
                entry
                    .response
                    .ok_or_else(|| anyhow::anyhow!("提问成功但缺少已接收的回答"))?
            } else {
                Value::Null
            };
            let output = json!({"ok":success,"outcome":body["outcome"],"result":value,"kernel_call_id":original,"agent_id":ctx.agent_id,"output_available":matches!(name,"update_plan"|"request_user_input"),"_approval_required":false});
            let criteria = ctx.criteria.lock().await.clone();
            let mut progress = ctx.progress.lock().await;
            progress.effect(name, &entry.args, &output);
            ctx.app.store.commit_call(
                &ctx.rid,
                &call,
                &output,
                &json!({"schema_version":1,"progress":&*progress,"acceptance":criteria}),
            )?;
            drop(progress);
            ctx.emit(json!({"kind":"tool_output_delta","call_id":call,"tool":name,"text":output.to_string()}))?;
            ctx.emit(json!({"kind":"tool_result","call_id":call,"tool":name,"ok":success}))?;
        }
        _ => anyhow::bail!("未知 app-server 回调"),
    }
    Ok(())
}

pub(super) async fn abort_turn(control: &Control, thread: &str, turn: &str) {
    if let Some(token) = control
        .scopes
        .lock()
        .await
        .get(&(thread.into(), turn.into()))
    {
        token.cancel();
    }
}

pub(super) async fn server_request(
    ctx: Arc<RunContext>,
    control: Arc<Control>,
    event: Value,
) -> Result<()> {
    let p = &event["params"];
    let method = event["method"].as_str().unwrap_or("");
    let thread = p["threadId"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("app-server 工具请求缺少 threadId"))?;
    let scope = control
        .scope(&ctx, thread, p["turnId"].as_str().unwrap_or(""))
        .await;
    let result = match method {
        "item/tool/call" => {
            let original = p["callId"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("缺少 callId"))?;
            let call = scope.agent_id.as_ref().map_or_else(
                || original.to_owned(),
                |agent| format!("agent:{agent}:{original}"),
            );
            let tool = p["tool"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("缺少工具名"))?;
            ensure!(
                !crate::plugin_hooks::models::is_scope(&scope)
                    || crate::plugin_hooks::models::tool_allowed(tool),
                "检查agent请求了范围外工具"
            );
            let output = match crate::tools::dispatch(
                scope.clone(),
                tool,
                p["arguments"].clone(),
                &call,
                if crate::plugin_hooks::models::is_scope(&scope) {
                    scope.capabilities["hook_evaluation"]["call_id"].as_str()
                } else {
                    None
                },
            )
            .await
            {
                Ok(value) => value,
                Err(error) => json!({"ok":false,"error":error.to_string()}),
            };
            let projected = crate::tools::model_projection(&ctx.rid, &call, &output);
            let mut items = vec![json!({"type":"inputText","text":projected.to_string()})];
            items.extend(
                crate::browser_media::images(&scope, &output)?
                    .into_iter()
                    .map(|url| json!({"type":"inputImage","imageUrl":url})),
            );
            json!({"success":output["ok"]!=false,"contentItems":items})
        }
        "item/tool/requestUserInput" => {
            ensure!(scope.agent_id.is_none(), "子任务不能向主聊天提问");
            let call = p["itemId"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("缺少 itemId"))?;
            let questions = crate::interaction_tools::questions(p["questions"].clone())?;
            let questions = crate::interaction_tools::ui_questions(&questions);
            let body = scope
                .interact(
                    "user_question",
                    json!({"call_id":call,"questions":questions}),
                )
                .await?;
            let response = crate::interaction_tools::response(&questions, &body)?;
            let value = serde_json::to_value(response)?;
            control
                .native
                .lock()
                .await
                .get_mut(call)
                .ok_or_else(|| anyhow::anyhow!("提问工具生命周期不存在"))?
                .response = Some(value.clone());
            value
        }
        _ => {
            control.rpc.send(json!({"id":event["id"],"error":{"code":-32601,"message":"Workbench does not authorize this server request"}})).await?;
            anyhow::bail!("拒绝未经工作台授权的 app-server 请求：{method}");
        }
    };
    if !scope.cancel.is_cancelled() {
        control
            .rpc
            .send(json!({"id":event["id"],"result":result}))
            .await?;
    }
    Ok(())
}
