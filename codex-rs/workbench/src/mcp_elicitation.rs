//! Typed MCP forms over the existing durable user-interaction boundary.
use crate::{Workbench, runtime::RunContext};
use anyhow::{Result, ensure};
use codex_rmcp_client::{Elicitation, ElicitationAction, ElicitationResponse, SendElicitation};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;

pub const TIMEOUT: Duration = Duration::from_secs(120);
pub const CALL_WALL_TIMEOUT: Duration = Duration::from_secs(600);
fn cancel() -> ElicitationResponse {
    ElicitationResponse {
        action: ElicitationAction::Cancel,
        content: None,
        meta: None,
    }
}

pub struct Handler {
    ctx: Arc<RunContext>,
    connector: Value,
    cancel: CancellationToken,
    authority: Option<crate::mcp::AuthorityCheck>,
    pub active: AtomicBool,
    count: AtomicUsize,
}
impl Handler {
    pub fn new(
        ctx: &RunContext,
        connector: &Value,
        cancel: CancellationToken,
        authority: Option<crate::mcp::AuthorityCheck>,
    ) -> Arc<Self> {
        Arc::new(Self {
            ctx: ctx.for_kernel_scope(ctx.agent_id.clone(), ctx.cancel.clone()),
            connector: json!({"id":connector["id"],"name":connector["name"]}),
            cancel,
            authority,
            active: AtomicBool::new(false),
            count: AtomicUsize::new(0),
        })
    }
    pub fn callback(handler: Option<Arc<Self>>) -> SendElicitation {
        Box::new(move |id, request| {
            let handler = handler.clone();
            Box::pin(async move {
                let Some(handler) = handler else {
                    return Ok(cancel());
                };
                if !handler.active.load(Ordering::SeqCst)
                    || handler.cancel.is_cancelled()
                    || handler.count.fetch_add(1, Ordering::SeqCst) >= 16
                {
                    return Ok(cancel());
                }
                if handler
                    .authority
                    .as_ref()
                    .is_some_and(|check| check().is_err())
                {
                    handler.cancel.cancel();
                    return Ok(cancel());
                }
                let mut payload = match request_payload(request) {
                    Ok(payload) => payload,
                    Err(_) => {
                        handler.ctx.emit(json!({"kind":"mcp_elicitation_rejected","connector_id":handler.connector["id"],"message":"MCP请求格式不受支持，已取消"}))?;
                        return Ok(cancel());
                    }
                };
                payload["mcp_request_id"] = serde_json::to_value(id)?;
                payload["connector"] = handler.connector.clone();
                payload["thread_id"] = json!(handler.ctx.request.thread_id);
                payload["run_id"] = json!(handler.ctx.rid);
                payload["agent_id"] = json!(handler.ctx.agent_id);
                let reply = handler
                    .ctx
                    .interact_for("mcp_elicitation", payload, Some(TIMEOUT));
                tokio::pin!(reply);
                let mut check = tokio::time::interval(Duration::from_millis(250));
                let result = loop {
                    tokio::select! {biased;_=handler.cancel.cancelled()=>return Ok(cancel()),_=handler.ctx.cancel.cancelled()=>return Ok(cancel()),_=check.tick()=>{if handler.authority.as_ref().is_some_and(|check|check().is_err()){handler.cancel.cancel();return Ok(cancel())}},result=&mut reply=>break result}
                };
                if handler.cancel.is_cancelled()
                    || handler
                        .authority
                        .as_ref()
                        .is_some_and(|check| check().is_err())
                {
                    handler.cancel.cancel();
                    return Ok(cancel());
                }
                match result {
                    Ok(value) => Ok(serde_json::from_value(value)?),
                    Err(_) => Ok(cancel()),
                }
            })
        })
    }
}

pub fn request_payload(request: Elicitation) -> Result<Value> {
    let raw = match request {
        Elicitation::Mcp(request) => serde_json::to_value(request)?,
        Elicitation::OpenAiForm {
            message,
            requested_schema,
            ..
        }
        | Elicitation::OpenAiElicitationForm {
            message,
            requested_schema,
            ..
        } => json!({"mode":"form","message":message,"requestedSchema":requested_schema}),
        _ => anyhow::bail!("不支持的验证请求"),
    };
    let message = raw["message"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 4000)
        .ok_or_else(|| anyhow::anyhow!("MCP请求正文无效"))?;
    match raw["mode"].as_str().unwrap_or("form") {
        "form" => {
            Ok(json!({"mode":"form","message":message,"schema":schema(&raw["requestedSchema"])?}))
        }
        "url" => {
            let url = url::Url::parse(raw["url"].as_str().unwrap_or(""))?;
            ensure!(
                (url.scheme() == "https"
                    || url.scheme() == "http"
                        && matches!(
                            url.host_str(),
                            Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
                        ))
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.as_str().len() <= 4000,
                "MCP网址无效"
            );
            Ok(
                json!({"mode":"url","message":message,"url":url.as_str(),"mcp_elicitation_id":raw["elicitationId"]}),
            )
        }
        _ => anyhow::bail!("不支持的请求模式"),
    }
}
fn keys(value: &Value, allowed: &[&str]) -> Result<()> {
    ensure!(
        value
            .as_object()
            .is_some_and(|o| o.keys().all(|k| allowed.contains(&k.as_str()))),
        "表单包含不支持的字段"
    );
    Ok(())
}
fn labels(value: &Value) -> Result<()> {
    for key in ["title", "description"] {
        if let Some(v) = value.get(key) {
            ensure!(v.as_str().is_some_and(|s| s.len() <= 2000), "表单标签无效")
        }
    }
    Ok(())
}
fn choices(value: &mut Value) -> Result<()> {
    if let Some(options) = value.get("oneOf").or_else(|| value.get("anyOf")).cloned() {
        let options = options
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 50)
            .ok_or_else(|| anyhow::anyhow!("选项无效"))?;
        let mut values = Vec::new();
        let mut titles = Vec::new();
        for option in options {
            keys(option, &["const", "title"])?;
            let v = option["const"]
                .as_str()
                .filter(|s| s.len() <= 4000)
                .ok_or_else(|| anyhow::anyhow!("选项无效"))?;
            values.push(json!(v));
            titles.push(option.get("title").cloned().unwrap_or(json!(v)));
            labels(option)?;
        }
        if let Some(o) = value.as_object_mut() {
            o.remove("oneOf");
            o.remove("anyOf");
        }
        value["enum"] = json!(values);
        value["enumNames"] = json!(titles);
    }
    if let Some(options) = value.get("enum") {
        let values = options
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 50)
            .ok_or_else(|| anyhow::anyhow!("选项无效"))?;
        ensure!(
            values
                .iter()
                .all(|v| v.is_string() && v.as_str().is_some_and(|s| s.len() <= 4000)),
            "选项必须是字符串"
        );
        let mut unique = std::collections::HashSet::new();
        ensure!(
            values
                .iter()
                .all(|v| unique.insert(v.as_str().unwrap_or(""))),
            "选项不能重复"
        );
    }
    if let Some(names) = value.get("enumNames") {
        ensure!(
            names.as_array().is_some_and(|names| names.len()
                == value["enum"].as_array().map_or(0, Vec::len)
                && names
                    .iter()
                    .all(|s| s.as_str().is_some_and(|s| s.len() <= 2000))),
            "选项标签无效"
        );
    }
    Ok(())
}
pub fn schema(raw: &Value) -> Result<Value> {
    ensure!(raw.to_string().len() <= 32000, "表单超过32 KB");
    keys(
        raw,
        &[
            "type",
            "properties",
            "required",
            "title",
            "description",
            "additionalProperties",
        ],
    )?;
    labels(raw)?;
    ensure!(raw["type"] == "object", "表单必须是对象");
    let props = raw["properties"]
        .as_object()
        .filter(|p| p.len() <= 20)
        .ok_or_else(|| anyhow::anyhow!("表单最多20个字段"))?;
    let mut normalized = raw.clone();
    for (name, field) in props {
        ensure!(
            !name.is_empty() && name.len() <= 100 && !name.chars().any(char::is_control),
            "字段名称无效"
        );
        keys(
            field,
            &[
                "type",
                "title",
                "description",
                "default",
                "enum",
                "enumNames",
                "oneOf",
                "minLength",
                "maxLength",
                "format",
                "minimum",
                "maximum",
                "items",
                "minItems",
                "maxItems",
                "uniqueItems",
            ],
        )?;
        labels(field)?;
        let mut field = field.clone();
        choices(&mut field)?;
        ensure!(
            field["type"] == "array" || field.get("items").is_none(),
            "非数组不能包含子字段"
        );
        match field["type"].as_str() {
            Some("string") => {
                ensure!(
                    field.get("format").is_none_or(|v| matches!(
                        v.as_str(),
                        Some("date" | "date-time" | "email" | "uri")
                    )),
                    "不支持的文本格式"
                );
            }
            Some("number" | "integer" | "boolean") => {
                ensure!(field.get("enum").is_none(), "不支持的选项类型")
            }
            Some("array") => {
                keys(
                    &field["items"],
                    &["type", "enum", "enumNames", "oneOf", "anyOf"],
                )?;
                choices(&mut field["items"])?;
                ensure!(
                    field["items"].get("type").is_none_or(|t| t == "string"),
                    "多选选项必须是字符串"
                );
                field["items"]["type"] = json!("string");
                ensure!(field["items"]["enum"].is_array(), "数组仅支持多选枚举");
                field["uniqueItems"] = json!(true);
            }
            _ => anyhow::bail!("不支持的字段类型"),
        }
        if let Some(default) = field.get("default") {
            ensure!(
                jsonschema::validator_for(&field)?.is_valid(default),
                "表单默认值不符合字段类型"
            );
        }
        if let Some(names) = field.get("enumNames") {
            ensure!(
                names.as_array().is_some_and(|names| names.len()
                    == field["enum"].as_array().map_or(0, Vec::len)
                    && names
                        .iter()
                        .all(|s| s.as_str().is_some_and(|s| s.len() <= 2000))),
                "选项标签无效"
            );
        }
        normalized["properties"][name] = field;
    }
    if let Some(required) = raw.get("required") {
        let list = required
            .as_array()
            .filter(|a| a.len() <= 20)
            .ok_or_else(|| anyhow::anyhow!("必填字段无效"))?;
        ensure!(
            list.iter()
                .all(|v| v.as_str().is_some_and(|s| props.contains_key(s))),
            "必填字段无效"
        );
    }
    normalized["additionalProperties"] = json!(false);
    jsonschema::validator_for(&normalized)?;
    Ok(normalized)
}
pub fn draft(payload: &Value, data: &Value) -> Result<()> {
    ensure!(data.to_string().len() <= 32000, "表单草稿超过32 KB");
    let values = data
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("草稿必须是对象"))?;
    let props = payload["schema"]["properties"]
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("非表单请求没有草稿"))?;
    for (key, value) in values {
        ensure!(props.contains_key(key), "草稿包含未知字段");
        let field = &props[key];
        let valid = match field["type"].as_str() {
            Some("boolean") => value.is_boolean(),
            Some("array") => value.as_array().is_some_and(|a| {
                a.len() <= 50
                    && a.iter()
                        .all(|v| v.as_str().is_some_and(|s| s.len() <= 4000))
            }),
            Some("number" | "integer") => {
                value.is_number() || value.as_str().is_some_and(|s| s.len() <= 100)
            }
            _ => value.as_str().is_some_and(|s| s.len() <= 4000),
        };
        ensure!(valid, "草稿字段类型无效");
    }
    Ok(())
}
pub fn response(payload: &Value, body: &Value) -> Result<Value> {
    keys(
        body,
        &["run_id", "thread_id", "revision", "action", "content"],
    )?;
    let action = body["action"]
        .as_str()
        .filter(|s| matches!(*s, "accept" | "decline" | "cancel"))
        .ok_or_else(|| anyhow::anyhow!("回复动作无效"))?;
    let content = if action == "accept" && payload["mode"] == "form" {
        let value = &body["content"];
        draft(payload, value)?;
        ensure!(value.to_string().len() <= 32000, "回复超过32 KB");
        let validator = jsonschema::options()
            .should_validate_formats(true)
            .build(&payload["schema"])?;
        ensure!(validator.is_valid(value), "请完整填写表单并检查字段格式");
        value.clone()
    } else {
        ensure!(body["content"].is_null(), "此动作不能携带表单数据");
        Value::Null
    };
    Ok(json!({"action":action,"content":content,"_meta":null}))
}

pub async fn handle(app: &Arc<Workbench>, method: &str, id: &str, body: &Value) -> Result<Value> {
    let mut senders = app.runtime.interactions.lock().await;
    let prior = app
        .store
        .entity("interaction", id)?
        .filter(|i| i["kind"] == "mcp_elicitation")
        .ok_or_else(|| anyhow::anyhow!("MCP交互不存在"))?;
    ensure!(
        prior["run_id"] == body["run_id"] && prior["payload"]["thread_id"] == body["thread_id"],
        "交互不属于当前运行或聊天"
    );
    if method == "GET" {
        return Ok(prior);
    }
    let answer = if method == "POST" {
        Some(response(&prior["payload"], body)?)
    } else {
        None
    };
    if let Some(answer) = &answer
        && matches!(prior["status"].as_str(), Some("responding" | "answered"))
        && prior["response"] == *answer
    {
        return Ok(json!({"resolved":true}));
    }
    ensure!(
        prior["status"] == "pending" && senders.get(id).is_some_and(|s| !s.is_closed()),
        "交互已结束或中断"
    );
    let run = app.store.run(prior["run_id"].as_str().unwrap_or(""))?;
    ensure!(
        matches!(run["status"].as_str(), Some("running" | "waiting")),
        "运行已结束"
    );
    let expires = chrono::DateTime::parse_from_rfc3339(prior["expires_at"].as_str().unwrap_or(""))?;
    ensure!(chrono::Utc::now() < expires, "表单已超时");
    let mut next = prior.clone();
    if method == "PATCH" {
        keys(body, &["run_id", "thread_id", "revision", "data"])?;
        ensure!(
            body["revision"] == prior["revision"],
            "表单草稿版本冲突，请重新读取"
        );
        draft(&prior["payload"], &body["data"])?;
        next["draft"] = body["data"].clone();
        next["revision"] = json!(prior["revision"].as_u64().unwrap_or(0) + 1);
        ensure!(
            app.store
                .compare_and_put("interaction", id, &prior, &next)?,
            "草稿版本冲突"
        );
        return Ok(next);
    }
    ensure!(method == "POST", "MCP交互接口不存在");
    let answer = answer.ok_or_else(|| anyhow::anyhow!("回复无效"))?;
    next["status"] = json!("responding");
    next["response"] = answer.clone();
    ensure!(
        app.store
            .compare_and_put("interaction", id, &prior, &next)?,
        "交互状态已变化"
    );
    let sender = senders
        .remove(id)
        .ok_or_else(|| anyhow::anyhow!("交互已中断"))?;
    sender
        .send(answer)
        .map_err(|_| anyhow::anyhow!("交互已结束"))?;
    Ok(json!({"resolved":true}))
}
