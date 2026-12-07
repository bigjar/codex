//! Browser panel, computer-use panel, image search, and computer-history HTTP routes.

use super::extract::{OptionalJson, decode_tail, no_store, reply};
use crate::{
    Workbench,
    error::{AppError, AppResult},
};
use axum::{
    Router,
    extract::{Path, Query, State},
    http::Method,
    response::Response,
    routing::{any, get, post},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

pub(super) fn router() -> Router<Arc<Workbench>> {
    Router::new()
        .route("/computer/{thread_id}", get(computer_panel))
        .route("/computer/{thread_id}/reference", post(computer_reference))
        .route(
            "/computer/{thread_id}/{operation}",
            post(computer_operation),
        )
        .route("/browser/{thread_id}", get(browser_panel))
        .route("/browser/{thread_id}/images", post(browser_images))
        .route("/browser/{thread_id}/input", post(browser_input))
        .route("/browser/{thread_id}/{operation}", post(browser_operation))
        .route("/computer-history", any(computer_history_root))
        .route("/computer-history/{*rest}", any(computer_history_tail))
}

fn browser_thread(app: &Workbench, thread_id: &str, workspace: Option<&str>) -> AppResult<Value> {
    let thread = app
        .store
        .entity("thread", thread_id)?
        .ok_or_else(|| AppError::not_found("会话不存在"))?;
    if !thread["role"].is_null() {
        return Err(AppError::bad_request("子任务不能使用浏览器面板"));
    }
    if !workspace.is_some_and(|id| thread["workspace_id"] == id) {
        return Err(AppError::bad_request("浏览器会话不属于当前项目"));
    }
    let project = app
        .store
        .entity("project", workspace.unwrap_or_default())?
        .ok_or_else(|| AppError::not_found("项目不存在"))?;
    if project["closed"] == true || thread["archived"] == true {
        return Err(AppError::bad_request("项目或会话已关闭"));
    }
    Ok(thread)
}

fn browser_busy(app: &Workbench, thread_id: &str) -> AppResult<bool> {
    Ok(app
        .store
        .runs(Some(thread_id))?
        .iter()
        .any(|run| matches!(run["status"].as_str(), Some("running" | "waiting"))))
}

fn browser_session_key(thread: &Value, thread_id: &str) -> String {
    crate::types::sha(
        format!(
            "{}:{thread_id}",
            thread["workspace_id"].as_str().unwrap_or("default")
        )
        .as_bytes(),
    )
}

async fn computer_panel(
    State(app): State<Arc<Workbench>>,
    Path(thread_id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    browser_thread(
        &app,
        &thread_id,
        query.get("workspace_id").map(String::as_str),
    )?;
    Ok(no_store(reply(app.computer.panel(&thread_id).await?)))
}

async fn computer_reference(
    State(app): State<Arc<Workbench>>,
    Path(thread_id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    let thread = browser_thread(&app, &thread_id, body["workspace_id"].as_str())?;
    let scope = crate::workspace::Scope::resolve(
        &app,
        thread["workspace_id"].as_str().unwrap_or(""),
        &thread_id,
    )?;
    Ok(reply(
        crate::computer::reference_payload(&app, &scope, &body).await?,
    ))
}

async fn computer_operation(
    State(app): State<Arc<Workbench>>,
    Path((thread_id, operation)): Path<(String, String)>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    browser_thread(&app, &thread_id, body["workspace_id"].as_str())?;
    if browser_busy(&app, &thread_id)? {
        return Err(AppError::conflict("会话正在运行，请等待结束后操作桌面面板"));
    }
    let value = match operation.as_str() {
        "frontmost" => app.computer.inspect_frontmost(&thread_id).await?,
        "allow" => {
            app.computer
                .configure_access(&app, &thread_id, &body)
                .await?
        }
        "permissions" => {
            if body.get("automatic").is_some() && !body["automatic"].is_boolean() {
                return Err(AppError::bad_request("automatic 必须为布尔值"));
            }
            app.computer
                .permissions(body["automatic"].as_bool().unwrap_or(false))
                .await?
        }
        "snapshot" => {
            if body.get("window_id").is_some() && body["window_id"].as_u64().is_none() {
                return Err(AppError::bad_request("窗口 ID 无效"));
            }
            app.computer
                .inspect(
                    &thread_id,
                    body["app_id"].as_str().unwrap_or(""),
                    body["window_id"].as_u64(),
                )
                .await?
        }
        "acknowledge" => app.computer.acknowledge(&app, &thread_id).await?,
        _ => return Err(AppError::not_found("桌面面板操作不存在")),
    };
    Ok(reply(value))
}

async fn browser_panel(
    State(app): State<Arc<Workbench>>,
    Path(thread_id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    let thread = browser_thread(
        &app,
        &thread_id,
        query.get("workspace_id").map(String::as_str),
    )?;
    let session = browser_session_key(&thread, &thread_id);
    let mut response = app
        .browser
        .view(
            &session,
            query.get("after").and_then(|value| value.parse().ok()),
            query.get("tab_id").map(String::as_str),
        )
        .await?;
    response["result"]["busy"] = json!(browser_busy(&app, &thread_id)?);
    Ok(no_store(reply(response)))
}

async fn browser_images(
    State(app): State<Arc<Workbench>>,
    Path(thread_id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let thread = browser_thread(&app, &thread_id, body["workspace_id"].as_str())?;
    let scope = crate::workspace::Scope::resolve(
        &app,
        thread["workspace_id"].as_str().unwrap_or(""),
        &thread_id,
    )?;
    Ok(reply(
        crate::image_search::handle(app, &scope, &body).await?,
    ))
}

async fn browser_operation(
    State(app): State<Arc<Workbench>>,
    Path((thread_id, operation)): Path<(String, String)>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    if !matches!(
        operation.as_str(),
        "control" | "downloads" | "capture" | "profile" | "external" | "selection"
    ) {
        return Err(AppError::not_found(format!(
            "接口不存在：POST browser/{thread_id}/{operation}"
        )));
    }
    let _gate = app.configuration_gate.acquire().await?;
    let thread = browser_thread(&app, &thread_id, body["workspace_id"].as_str())?;
    let session = browser_session_key(&thread, &thread_id);
    match operation.as_str() {
        "external" => {
            if browser_busy(&app, &thread_id)? {
                return Err(AppError::conflict("请等待运行结束后连接外部浏览器"));
            }
            Ok(reply(app.browser.external(&session, &body).await?))
        }
        "selection" => {
            let view = body["view_id"]
                .as_str()
                .ok_or_else(|| AppError::bad_request("缺少画面标识"))?;
            let selected = app.browser.selection(&session, view).await?;
            if selected["ok"] != true {
                return Err(AppError::bad_request("页面选区不可用"));
            }
            let scope = crate::workspace::Scope::resolve(
                &app,
                thread["workspace_id"].as_str().unwrap_or(""),
                &thread_id,
            )?;
            use base64::Engine;
            let created = crate::attachments::create(
                &app,
                &scope,
                &json!({"files":[{"name":"browser-selection.json","data":base64::engine::general_purpose::STANDARD.encode(selected["result"].to_string().as_bytes())}]}),
            )
            .await?;
            Ok(reply(
                json!({"ok": true, "attachment": created["attachments"][0]}),
            ))
        }
        "control" => {
            let action = body["action"].as_str().unwrap_or("");
            if action == "release" && browser_busy(&app, &thread_id)? {
                return Err(AppError::conflict("请等待当前运行结束后交还浏览器"));
            }
            let result = app.browser.control(&session, action).await?;
            if action == "takeover" {
                for run in app
                    .store
                    .active_runs()?
                    .iter()
                    .filter(|r| r["thread_id"] == thread_id)
                {
                    app.cancel_run(run["id"].as_str().unwrap_or("")).await?;
                }
            }
            Ok(reply(result))
        }
        "downloads" => {
            let action = body["action"].as_str().unwrap_or("list");
            if action == "delete" && browser_busy(&app, &thread_id)? {
                return Err(AppError::conflict("请等待运行结束后删除下载"));
            }
            Ok(reply(
                app.browser
                    .downloads(&session, action, body["download_id"].as_str())
                    .await?,
            ))
        }
        "profile" => {
            if browser_busy(&app, &thread_id)? {
                return Err(AppError::conflict("请等待运行结束后清理登录状态"));
            }
            if body["action"] != "clear" {
                return Err(AppError::bad_request("登录状态动作无效"));
            }
            let input = body["input_id"]
                .as_str()
                .filter(|s| crate::types::valid_id(s))
                .ok_or_else(|| AppError::bad_request("缺少操作标识"))?;
            Ok(reply(app.browser.clear_profile(&session, input).await?))
        }
        _ => {
            let view = body["view_id"]
                .as_str()
                .ok_or_else(|| AppError::bad_request("缺少画面标识"))?;
            let seq = body["frame_seq"]
                .as_u64()
                .ok_or_else(|| AppError::bad_request("缺少画面序号"))?;
            let frame = app.browser.capture_view(&session, view, seq).await?;
            if frame["ok"] != true || !frame["result"]["image"].is_string() {
                return Err(AppError::bad_request("画面快照不可用"));
            }
            let scope = crate::workspace::Scope::resolve(
                &app,
                thread["workspace_id"].as_str().unwrap_or(""),
                &thread_id,
            )?;
            let created = crate::attachments::create(
                &app,
                &scope,
                &json!({"files":[{"name":format!("browser-frame-{seq}.jpg"),"data":frame["result"]["image"]}]}),
            )
            .await?;
            Ok(reply(json!({
                "ok": true,
                "attachment": created["attachments"][0],
                "source": {"url": frame["result"]["url"], "view_id": view, "frame_seq": seq}
            })))
        }
    }
}

async fn browser_input(
    State(app): State<Arc<Workbench>>,
    Path(thread_id): Path<String>,
    OptionalJson(mut body): OptionalJson,
) -> AppResult<Response> {
    let _guard = app.configuration_gate.acquire().await?;
    let thread = browser_thread(&app, &thread_id, body["workspace_id"].as_str())?;
    if browser_busy(&app, &thread_id)? {
        return Err(AppError::conflict(
            "模型正在运行，浏览器暂时仅可预览；请等待任务结束",
        ));
    }
    let input_id = body["input_id"]
        .as_str()
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 100
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
        .ok_or_else(|| AppError::bad_request("浏览器输入 ID 无效"))?;
    let record_id = crate::types::sha(format!("{thread_id}:{input_id}").as_bytes());
    let fingerprint = crate::types::sha(body.to_string().as_bytes());
    if let Some(record) = app.store.entity("browser_input", &record_id)? {
        if record["fingerprint"].is_string() && record["fingerprint"] != fingerprint {
            return Err(AppError::bad_request("重复浏览器输入 ID 的内容不一致"));
        }
        if record["status"] != "completed" {
            return Err(AppError::bad_request(
                "此浏览器操作已发送但结果未知，请检查页面，不要重试",
            ));
        }
        return Ok(reply(record["response"].clone()));
    }
    let action = body["action"].as_str().unwrap_or("").to_string();
    if ![
        "navigate",
        "reload",
        "back",
        "forward",
        "click",
        "scroll",
        "text",
        "key",
        "close",
        "tab_open",
        "tab_select",
        "tab_close",
        "upload",
    ]
    .contains(&action.as_str())
    {
        return Err(AppError::bad_request("不支持的浏览器操作"));
    }
    let session = browser_session_key(&thread, &thread_id);
    // Store identity/status only: never persist passwords, typed text or frames.
    let mut record = json!({
        "fingerprint": if action == "upload" { json!(fingerprint) } else { Value::Null },
        "id": record_id,
        "thread_id": thread_id,
        "action": action,
        "status": "sent",
        "created_at": crate::types::now()
    });
    if action == "upload" {
        let scope = crate::workspace::Scope::resolve(
            &app,
            thread["workspace_id"].as_str().unwrap_or("default"),
            &thread_id,
        )?;
        body["files"] = crate::browser_media::uploads(&app, &scope, &body).await?;
        if let Some(obj) = body.as_object_mut() {
            obj.remove("paths");
        }
    }
    app.store.put("browser_input", &record_id, record.clone())?;
    let response = app.browser.input(&session, body).await;
    match response {
        Ok(value) => {
            record["status"] = json!(if value["outcome_unknown"] == true {
                "unknown"
            } else {
                "completed"
            });
            record["response"] = json!({
                "ok": value["ok"],
                "result": {"open": value["result"]["open"]},
                "error": if value["ok"] == false { json!("此前浏览器操作失败，请查看页面") } else { Value::Null }
            });
            app.store.put("browser_input", &record_id, record)?;
            Ok(reply(value))
        }
        Err(error) => {
            record["status"] = json!("unknown");
            app.store.put("browser_input", &record_id, record)?;
            Err(error.into())
        }
    }
}

async fn computer_history_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let query_value = serde_json::to_value(&query)?;
    Ok(reply(
        crate::computer_history::handle(app, method.as_str(), &[], &body, &query_value).await?,
    ))
}

async fn computer_history_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(rest): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    let query_value = serde_json::to_value(&query)?;
    Ok(reply(
        crate::computer_history::handle(app, method.as_str(), &refs, &body, &query_value).await?,
    ))
}
