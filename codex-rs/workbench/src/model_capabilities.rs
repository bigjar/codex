//! Explicit, bounded sample checks. No returned tool call is ever executed.
use crate::{
    Workbench,
    config::ModelSettings,
    types::{now, sha, valid_id},
};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Mutex, Notify};
use tokio_util::sync::CancellationToken;
const FEATURES: &[&str] = &[
    "text",
    "tools",
    "images",
    "streaming",
    "structured",
    "reasoning",
];
const BODY_LIMIT: usize = 256_000;
struct Active {
    id: String,
    configuration: String,
    cancel: CancellationToken,
    done: AtomicBool,
    notify: Notify,
}
type Registry = Mutex<HashMap<PathBuf, Arc<Active>>>;
fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}
fn fingerprint(model: &ModelSettings) -> String {
    sha(serde_json::to_vec(model).unwrap_or_default().as_slice())
}
fn unknown() -> Value {
    FEATURES
        .iter()
        .map(|name| {
            (
                (*name).to_string(),
                json!({"status":"unknown","reason":"not_checked"}),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}
fn public_operation(mut value: Value) -> Value {
    value.as_object_mut().map(|v| v.remove("request"));
    value
}
fn report(app: &Workbench, model: &ModelSettings) -> Result<Value> {
    let configuration = fingerprint(model);
    let features = app
        .store
        .entity("model_capability_matrix", &configuration)?
        .map(|v| v["features"].clone())
        .unwrap_or_else(unknown);
    let mut operations = app.store.entities("model_capability_check")?;
    operations.sort_by_key(|v| v["created_at"].as_str().unwrap_or("").to_owned());
    Ok(
        json!({"configuration":configuration,"endpoint":model.endpoint().ok(),"model":model.model,"protocol":model.protocol,"features":features,"operations":operations.into_iter().rev().take(20).map(public_operation).collect::<Vec<_>>(),"limits":{"features":6,"max_output_tokens":512,"total_seconds":90,"response_bytes":BODY_LIMIT},"sample_only":true}),
    )
}
pub async fn shutdown(app: &Workbench) {
    let active = registry().lock().await.get(&app.data).cloned();
    if let Some(active) = active {
        active.cancel.cancel();
        loop {
            let done = active.notify.notified();
            if active.done.load(Ordering::Acquire) {
                break;
            }
            done.await
        }
    }
}
pub async fn handle(
    app: Arc<Workbench>,
    method: &str,
    parts: &[&str],
    body: Value,
) -> Result<Value> {
    if method == "GET" && parts.is_empty() {
        let model = app.model.lock().await.clone();
        let mut value = report(&app, &model)?;
        if let Some(active) = registry().lock().await.get(&app.data) {
            value["active"] = json!({"id":active.id,"configuration":active.configuration})
        }
        let live = value["active"]["id"].clone();
        if let Some(operations) = value["operations"].as_array_mut() {
            for operation in operations {
                if operation["status"] == "running" && operation["id"] != live {
                    operation["status"] = json!("unknown");
                    operation["phase"] = json!("interrupted_no_replay")
                }
            }
        }
        return Ok(value);
    }
    if method == "POST" && parts.len() == 2 && parts[1] == "cancel" {
        let active = registry().lock().await.get(&app.data).cloned();
        if let Some(active) = active.filter(|v| v.id == parts[0]) {
            active.cancel.cancel()
        }
        return app
            .store
            .entity("model_capability_check", parts[0])?
            .ok_or_else(|| anyhow::anyhow!("能力检查不存在"));
    }
    ensure!(method == "POST" && parts == ["check"], "能力检查操作不存在");
    let id = body["operation_id"]
        .as_str()
        .filter(|id| valid_id(id))
        .ok_or_else(|| anyhow::anyhow!("能力检查标识无效"))?
        .to_string();
    if let Some(previous) = app.store.entity("model_capability_check", &id)? {
        ensure!(
            previous["configuration"] == body["configuration"],
            "检查标识属于其他配置"
        );
        ensure!(
            previous["request"]["features"] == body["features"]
                && previous["request"]["max_output_tokens"] == body["max_output_tokens"]
                && previous["request"]["max_seconds"] == body["max_seconds"],
            "相同检查编号的请求内容不一致"
        );
        return Ok(public_operation(previous));
    }
    ensure!(body["reviewed"] == true, "请核对检查目标和请求预算");
    let model = app.model.lock().await.clone();
    ensure!(model.configured(), "请先保存模型配置");
    let configuration = fingerprint(&model);
    ensure!(
        body["configuration"] == configuration,
        "模型配置已变化，请刷新能力矩阵"
    );
    let features = body["features"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("请选择能力检查项"))?;
    ensure!(
        !features.is_empty() && features.len() <= FEATURES.len(),
        "一次检查需要1–6项"
    );
    let mut selected = Vec::new();
    for feature in features {
        let feature = feature
            .as_str()
            .filter(|v| FEATURES.contains(v))
            .ok_or_else(|| anyhow::anyhow!("未知检查项"))?;
        ensure!(!selected.iter().any(|v| v == feature), "检查项重复");
        selected.push(feature.to_string())
    }
    let tokens = body["max_output_tokens"]
        .as_u64()
        .filter(|v| (16..=512).contains(v))
        .ok_or_else(|| anyhow::anyhow!("每项输出预算需为16–512 tokens"))?;
    let seconds = body["max_seconds"]
        .as_u64()
        .filter(|v| (1..=30).contains(v))
        .ok_or_else(|| anyhow::anyhow!("每项时间预算需为1–30秒"))?;
    let active = Arc::new(Active {
        id: id.clone(),
        configuration: configuration.clone(),
        cancel: CancellationToken::new(),
        done: AtomicBool::new(false),
        notify: Notify::new(),
    });
    let mut registry = registry().lock().await;
    ensure!(
        !registry.contains_key(&app.data),
        "已有能力检查运行，请先取消或等待完成"
    );
    let operation = json!({"id":id,"configuration":configuration,"endpoint":model.endpoint()?,"model":model.model,"protocol":model.protocol,"status":"running","phase":"scheduled","created_at":now(),"results":{},"request":{"features":selected,"max_output_tokens":tokens,"max_seconds":seconds},"max_output_tokens":tokens,"max_seconds":seconds,"max_requests":selected.len(),"external_tools_executed":false});
    ensure!(
        app.store
            .insert_if_absent("model_capability_check", &id, &operation)?,
        "检查标识已登记，禁止自动重发"
    );
    registry.insert(app.data.clone(), active.clone());
    drop(registry);
    let initial = public_operation(operation.clone());
    tokio::spawn(async move {
        run(app, model, active, operation, selected, tokens, seconds).await;
    });
    Ok(initial)
}
struct Completion {
    app: Arc<Workbench>,
    active: Arc<Active>,
    finished: bool,
}
impl Drop for Completion {
    fn drop(&mut self) {
        if !self.finished
            && let Ok(Some(mut value)) = self
                .app
                .store
                .entity("model_capability_check", &self.active.id)
        {
            value["status"] = json!("unknown");
            value["phase"] = json!("interrupted_no_replay");
            let _ = self
                .app
                .store
                .put("model_capability_check", &self.active.id, value);
        }
        self.active.done.store(true, Ordering::Release);
        self.active.notify.notify_waiters();
        let data = self.app.data.clone();
        let id = self.active.id.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let mut registry = registry().lock().await;
                if registry.get(&data).is_some_and(|v| v.id == id) {
                    registry.remove(&data);
                }
            });
        }
    }
}
async fn run(
    app: Arc<Workbench>,
    model: ModelSettings,
    active: Arc<Active>,
    mut operation: Value,
    features: Vec<String>,
    tokens: u64,
    seconds: u64,
) {
    let mut completion = Completion {
        app: app.clone(),
        active: active.clone(),
        finished: false,
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    let mut matrix = app
        .store
        .entity("model_capability_matrix", &active.configuration)
        .ok()
        .flatten()
        .unwrap_or_else(|| json!({"id":active.configuration,"features":unknown()}));
    for feature in features {
        if active.cancel.is_cancelled() || tokio::time::Instant::now() >= deadline {
            operation["status"] = json!("cancelled");
            break;
        }
        if fingerprint(&*app.model.lock().await) != active.configuration {
            operation["status"] = json!("cancelled");
            operation["phase"] = json!("configuration_changed");
            break;
        }
        operation["phase"] = json!(feature);
        operation["results"][&feature] =
            json!({"status":"unknown","reason":"request_may_be_charged","phase":"sending"});
        if app
            .store
            .put("model_capability_check", &active.id, operation.clone())
            .is_err()
        {
            return;
        }
        let timeout = Duration::from_secs(seconds)
            .min(deadline.saturating_duration_since(tokio::time::Instant::now()));
        let check = tokio::select! {biased;_=active.cancel.cancelled()=>json!({"status":"unknown","reason":"cancelled_after_send_no_replay"}),_=configuration_changed(&app,&active.configuration)=>{active.cancel.cancel();json!({"status":"unknown","reason":"configuration_changed_after_send_no_replay"})},value=tokio::time::timeout(timeout,check(&model,&feature,tokens))=>match value{Ok(Ok(v))=>v,Ok(Err(_))=>json!({"status":"error","reason":"transport_or_protocol_error_no_retry"}),Err(_)=>json!({"status":"unknown","reason":"timeout_may_be_charged_no_replay"})}};
        let mut check = check;
        check["checked_at"] = json!(now());
        check["operation_id"] = json!(active.id);
        operation["results"][&feature] = check.clone();
        matrix["features"][&feature] = check;
        if app
            .store
            .put_entities(&[
                (
                    "model_capability_check".into(),
                    active.id.clone(),
                    operation.clone(),
                ),
                (
                    "model_capability_matrix".into(),
                    active.configuration.clone(),
                    matrix.clone(),
                ),
            ])
            .is_err()
        {
            return;
        }
    }
    if operation["status"] == "running" {
        operation["status"] = json!(if active.cancel.is_cancelled() {
            "cancelled"
        } else {
            "completed"
        })
    }
    operation["phase"] = json!("finished");
    operation["closed_at"] = json!(now());
    if app
        .store
        .put("model_capability_check", &active.id, operation)
        .is_ok()
    {
        completion.finished = true
    }
}
async fn configuration_changed(app: &Workbench, configuration: &str) {
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if fingerprint(&*app.model.lock().await) != configuration {
            return;
        }
    }
}
fn text(value: &Value, protocol: &str) -> String {
    if protocol == "chat" {
        return value["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .into();
    }
    value["output"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|v| v["content"].as_array().into_iter().flatten())
        .filter_map(|v| v["text"].as_str())
        .collect::<Vec<_>>()
        .join("")
}
fn image_challenge() -> Result<(String, String)> {
    const DIGITS: [[u8; 7]; 10] = [
        [14, 17, 19, 21, 25, 17, 14],
        [4, 12, 4, 4, 4, 4, 14],
        [14, 17, 1, 2, 4, 8, 31],
        [30, 1, 1, 14, 1, 1, 30],
        [2, 6, 10, 18, 31, 2, 2],
        [31, 16, 16, 30, 1, 1, 30],
        [14, 16, 16, 30, 17, 17, 14],
        [31, 1, 2, 4, 8, 8, 8],
        [14, 17, 17, 14, 17, 17, 14],
        [14, 17, 17, 15, 1, 1, 14],
    ];
    let digits = uuid::Uuid::new_v4().as_bytes()[..6]
        .iter()
        .map(|v| (b'0' + v % 10) as char)
        .collect::<String>();
    let mut image = image::RgbImage::from_pixel(320, 88, image::Rgb([255, 255, 255]));
    for (n, digit) in digits.bytes().enumerate() {
        for (row, bits) in DIGITS[(digit - b'0') as usize].iter().enumerate() {
            for col in 0..5 {
                if bits & (1 << (4 - col)) != 0 {
                    for dy in 0..8 {
                        for dx in 0..8 {
                            image.put_pixel(
                                16 + n as u32 * 48 + col * 8 + dx,
                                16 + row as u32 * 8 + dy,
                                image::Rgb([0, 0, 0]),
                            );
                        }
                    }
                }
            }
        }
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image).write_to(&mut bytes, image::ImageFormat::Png)?;
    Ok((
        digits,
        format!(
            "data:image/png;base64,{}",
            STANDARD.encode(bytes.into_inner())
        ),
    ))
}
fn request(model: &ModelSettings, feature: &str, tokens: u64) -> Result<(Value, String)> {
    let mut expected = format!("check_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let mut prompt = format!("Return only this exact text: {expected}");
    let mut image = None;
    if feature == "images" {
        let (value, url) = image_challenge()?;
        expected = value;
        image = Some(url);
        prompt="Read the six digits in the image. Return only those digits, without spaces or punctuation.".into()
    }
    let mut body = if model.protocol == "chat" {
        json!({"model":model.model,"messages":[{"role":"user","content":prompt}],"max_tokens":tokens,"stream":false})
    } else {
        json!({"model":model.model,"input":[{"role":"user","content":[{"type":"input_text","text":prompt}]}],"max_output_tokens":tokens,"stream":false})
    };
    if let Some(image) = image {
        if model.protocol == "chat" {
            body["messages"][0]["content"] = json!([{"type":"text","text":prompt},{"type":"image_url","image_url":{"url":image}}])
        } else {
            body["input"][0]["content"] = json!([{"type":"input_text","text":prompt},{"type":"input_image","image_url":image}])
        }
    }
    let schema = json!({"type":"object","properties":{"nonce":{"type":"string","enum":[expected]}},"required":["nonce"],"additionalProperties":false});
    if feature == "tools" {
        if model.protocol == "chat" {
            body["tools"] = json!([{"type":"function","function":{"name":"workbench_capability_probe","description":"Return the supplied nonce; this function is not executed.","parameters":schema,"strict":true}}]);
            body["tool_choice"] =
                json!({"type":"function","function":{"name":"workbench_capability_probe"}})
        } else {
            body["tools"] = json!([{"type":"function","name":"workbench_capability_probe","parameters":schema,"strict":true}]);
            body["tool_choice"] = json!({"type":"function","name":"workbench_capability_probe"})
        }
    }
    if feature == "structured" {
        if model.protocol == "chat" {
            body["response_format"] = json!({"type":"json_schema","json_schema":{"name":"capability_probe","strict":true,"schema":schema}})
        } else {
            body["text"] = json!({"format":{"type":"json_schema","name":"capability_probe","strict":true,"schema":schema}})
        }
    }
    if feature == "streaming" {
        body["stream"] = json!(true)
    }
    if feature == "reasoning"
        && let Some(effort) = &model.reasoning_effort
    {
        if model.protocol == "chat" {
            body["reasoning_effort"] = json!(effort)
        } else {
            body["reasoning"] = json!({"effort":effort})
        }
    }
    crate::gateway::apply_output_limit(&mut body, model, tokens);
    Ok((body, expected))
}
fn rejected(value: &Value, feature: &str) -> bool {
    let error = &value["error"];
    let code = error["code"].as_str().unwrap_or("");
    let param = error["param"].as_str().unwrap_or("");
    let names = match feature {
        "tools" => vec!["tools", "tool_choice"],
        "images" => vec!["image_url", "input_image", "image"],
        "streaming" => vec!["stream"],
        "structured" => vec!["response_format", "text.format", "json_schema"],
        "reasoning" => vec!["reasoning_effort", "reasoning.effort", "reasoning"],
        _ => vec![],
    };
    matches!(
        code,
        "unsupported_parameter" | "unsupported_value" | "not_supported"
    ) && names
        .iter()
        .any(|name| param == *name || param.starts_with(&format!("{name}.")))
}
async fn check(model: &ModelSettings, feature: &str, tokens: u64) -> Result<Value> {
    if feature == "reasoning" && model.reasoning_effort.is_none() {
        return Ok(
            json!({"status":"unknown","reason":"no_reasoning_effort_configured_no_request"}),
        );
    }
    let (body, expected) = request(model, feature, tokens)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .build()?;
    let mut call = client.post(model.endpoint()?).json(&body);
    if !model.api_key.is_empty() {
        call = call.bearer_auth(&model.api_key)
    }
    let mut response = call.send().await?;
    let status = response.status();
    let is_sse = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .is_some_and(|v| v.trim() == "text/event-stream")
        });
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= BODY_LIMIT, "能力检查响应过大");
        bytes.extend(chunk)
    }
    if !status.is_success() {
        let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        return Ok(
            json!({"status":if matches!(status.as_u16(),400|404|422)&&rejected(&value,feature){"rejected"}else{"error"},"reason":format!("http_{}",status.as_u16())}),
        );
    }
    if feature == "streaming" {
        if !is_sse {
            return Ok(json!({"status":"unknown","reason":"response_is_not_sse"}));
        }
        return Ok(stream_result(&bytes, &expected, &model.protocol));
    }
    let value: Value = serde_json::from_slice(&bytes)?;
    let used = value["usage"]["completion_tokens"]
        .as_u64()
        .or_else(|| value["usage"]["output_tokens"].as_u64());
    if used.is_some_and(|used| used > tokens) {
        return Ok(
            json!({"status":"error","reason":"provider_exceeded_requested_output_limit","reported_output_tokens":used}),
        );
    }
    let output = text(&value, &model.protocol);
    let verified = match feature {
        "text" | "images" => output.trim() == expected,
        "structured" => {
            serde_json::from_str::<Value>(output.trim()).ok() == Some(json!({"nonce":expected}))
        }
        "tools" => {
            let calls = if model.protocol == "chat" {
                value["choices"][0]["message"]["tool_calls"]
                    .as_array()
                    .map(|v| v.iter().collect::<Vec<_>>())
                    .unwrap_or_default()
            } else {
                value["output"]
                    .as_array()
                    .map(|v| {
                        v.iter()
                            .filter(|v| v["type"] == "function_call")
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            };
            let paired = calls.first().is_some_and(|call| {
                let (kind, id) = if model.protocol == "chat" {
                    (call["type"] == "function", &call["id"])
                } else {
                    (call["type"] == "function_call", &call["call_id"])
                };
                kind && id.as_str().is_some_and(|id| !id.is_empty())
            });
            let function = calls.first().map(|call| {
                if model.protocol == "chat" {
                    &call["function"]
                } else {
                    *call
                }
            });
            calls.len() == 1
                && paired
                && function.is_some_and(|function| {
                    function["name"] == "workbench_capability_probe"
                        && function["arguments"]
                            .as_str()
                            .and_then(|v| serde_json::from_str::<Value>(v).ok())
                            == Some(json!({"nonce":expected}))
                })
        }
        "reasoning" => {
            output.trim() == expected
                && (value["usage"]["completion_tokens_details"]["reasoning_tokens"]
                    .as_u64()
                    .unwrap_or(0)
                    > 0
                    || value["usage"]["output_tokens_details"]["reasoning_tokens"]
                        .as_u64()
                        .unwrap_or(0)
                        > 0
                    || value["output"]
                        .as_array()
                        .is_some_and(|items| items.iter().any(|v| v["type"] == "reasoning")))
        }
        _ => false,
    };
    Ok(
        json!({"status":if verified{"verified"}else{"unknown"},"reason":if verified {format!("{feature}_sample_valid")}else{"response_without_required_evidence".into()},"http_status":status.as_u16(),"sample_only":true}),
    )
}
fn stream_result(bytes: &[u8], expected: &str, protocol: &str) -> Value {
    let wire = String::from_utf8_lossy(bytes);
    let mut text = String::new();
    let mut terminal = false;
    let mut invalid = false;
    let mut frames = 0;
    for line in wire.lines() {
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if terminal {
            invalid = true;
            continue;
        }
        if data == "[DONE]" {
            if frames == 0 {
                invalid = true;
            }
            terminal = true;
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        if protocol == "chat" {
            if let Some(delta) = value["choices"][0]["delta"]["content"].as_str() {
                text.push_str(delta);
                frames += 1
            }
        } else {
            if value["type"] == "response.output_text.delta"
                && let Some(delta) = value["delta"].as_str()
            {
                text.push_str(delta);
                frames += 1
            }
            if value["type"] == "response.completed" {
                if frames == 0 {
                    invalid = true;
                }
                terminal = true
            }
        }
    }
    let verified = !invalid && frames > 0 && terminal && text.trim() == expected;
    json!({"status":if verified{"verified"}else{"unknown"},"reason":if verified{"stream_delta_and_terminal_verified"}else{"no_complete_sse_evidence"},"sample_only":true})
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::Body,
        extract::State,
        http::{Request, StatusCode},
        response::IntoResponse,
    };
    #[derive(Default)]
    struct Fake {
        mode: Mutex<String>,
        requests: Mutex<Vec<Value>>,
        received: Notify,
    }
    fn read_image_digits(content: &Value, response_protocol: bool) -> Option<String> {
        let url = if response_protocol {
            content[1]["image_url"].as_str()?
        } else {
            content[1]["image_url"]["url"].as_str()?
        };
        let image = image::load_from_memory(&STANDARD.decode(url.split(',').nth(1)?).ok()?)
            .ok()?
            .to_rgb8();
        let glyphs = [
            [14, 17, 19, 21, 25, 17, 14],
            [4, 12, 4, 4, 4, 4, 14],
            [14, 17, 1, 2, 4, 8, 31],
            [30, 1, 1, 14, 1, 1, 30],
            [2, 6, 10, 18, 31, 2, 2],
            [31, 16, 16, 30, 1, 1, 30],
            [14, 16, 16, 30, 17, 17, 14],
            [31, 1, 2, 4, 8, 8, 8],
            [14, 17, 17, 14, 17, 17, 14],
            [14, 17, 17, 15, 1, 1, 14],
        ];
        (0..6)
            .map(|digit| {
                let rows: Vec<u8> = (0..7)
                    .map(|row| {
                        (0..5).fold(0, |bits, col| {
                            bits * 2
                                + u8::from(
                                    image.get_pixel(20 + digit * 48 + col * 8, 20 + row * 8).0[0]
                                        < 128,
                                )
                        })
                    })
                    .collect();
                glyphs
                    .iter()
                    .position(|glyph| glyph.as_slice() == rows)
                    .map(|digit| char::from(b'0' + digit as u8))
            })
            .collect()
    }
    async fn provider(
        State(state): State<Arc<Fake>>,
        request: Request<Body>,
    ) -> axum::response::Response {
        assert_eq!(
            request.headers()["authorization"],
            "Bearer capability-test-key"
        );
        let response_protocol = request.uri().path().ends_with("responses");
        let bytes = axum::body::to_bytes(request.into_body(), 200000)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        state.requests.lock().await.push(body.clone());
        state.received.notify_waiters();
        let mode = state.mode.lock().await.clone();
        if mode == "hold" {
            futures::future::pending::<()>().await
        }
        let tools = body.get("tools").is_some();
        let structured = body.get("response_format").is_some() || body.get("text").is_some();
        if mode == "rejected" {
            return (
                StatusCode::BAD_REQUEST,
                axum::Json(json!({"error":{"code":"unsupported_parameter","param":"tools"}})),
            )
                .into_response();
        }
        if mode == "auth" {
            return (
                StatusCode::UNAUTHORIZED,
                axum::Json(json!({"error":{"code":"unsupported_parameter","param":"tools"}})),
            )
                .into_response();
        }
        let content = if response_protocol {
            &body["input"][0]["content"]
        } else {
            &body["messages"][0]["content"]
        };
        let prompt = content
            .as_str()
            .or_else(|| content[0]["text"].as_str())
            .unwrap_or("");
        let nonce = if tools {
            if response_protocol {
                body["tools"][0]["parameters"]["properties"]["nonce"]["enum"][0]
                    .as_str()
                    .unwrap()
                    .to_string()
            } else {
                body["tools"][0]["function"]["parameters"]["properties"]["nonce"]["enum"][0]
                    .as_str()
                    .unwrap()
                    .to_string()
            }
        } else if structured {
            let schema = if response_protocol {
                &body["text"]["format"]["schema"]
            } else {
                &body["response_format"]["json_schema"]["schema"]
            };
            schema["properties"]["nonce"]["enum"][0]
                .as_str()
                .unwrap()
                .to_string()
        } else {
            read_image_digits(content, response_protocol).unwrap_or_else(|| {
                prompt
                    .strip_prefix("Return only this exact text: ")
                    .unwrap_or("wrong_image_reading")
                    .to_string()
            })
        };
        let nonce = if matches!(mode.as_str(), "ignore" | "wrong_image") {
            "ignored".to_string()
        } else {
            nonce
        };
        if body["stream"] == true && mode != "ignore" {
            let split = nonce.len() / 2;
            let mut frames = String::new();
            for part in [&nonce[..split], &nonce[split..]] {
                let frame = if response_protocol {
                    json!({"type":"response.output_text.delta","delta":part})
                } else {
                    json!({"choices":[{"delta":{"content":part}}]})
                };
                frames.push_str(&format!("data: {frame}\n\n"))
            }
            if response_protocol {
                frames.push_str("data: {\"type\":\"response.completed\"}\n\n")
            } else {
                frames.push_str("data: [DONE]\n\n")
            }
            return axum::http::Response::builder()
                .header("content-type", "text/event-stream")
                .body(Body::from(frames))
                .unwrap();
        }
        let text = if structured {
            json!({"nonce":nonce}).to_string()
        } else {
            nonce.clone()
        };
        let value = if response_protocol {
            json!({"output":if tools&&mode!="ignore" {json!([{"type":"function_call","call_id":if mode=="missing_id"{Value::Null}else{json!("probe-call")},"name":"workbench_capability_probe","arguments":json!({"nonce":nonce}).to_string()}])}else{json!([{"type":"message","content":[{"type":"output_text","text":text}]}])},"usage":{"output_tokens_details":{"reasoning_tokens":if mode=="no_reasoning"{0}else{8}}}})
        } else {
            json!({"choices":[{"message":if tools&&mode!="ignore"{json!({"tool_calls":[{"id":if mode=="missing_id"{Value::Null}else{json!("probe-call")},"type":if mode=="wrong_type"{"custom"}else{"function"},"function":{"name":"workbench_capability_probe","arguments":json!({"nonce":nonce}).to_string()}}]})}else{json!({"content":text})}}],"usage":{"completion_tokens_details":{"reasoning_tokens":if mode=="no_reasoning"{0}else{8}}}})
        };
        axum::Json(value).into_response()
    }
    async fn fixture() -> Result<(
        tempfile::TempDir,
        Arc<Workbench>,
        Arc<Fake>,
        tokio::task::JoinHandle<()>,
    )> {
        let temp = tempfile::tempdir()?;
        let app = Workbench::open(temp.path().join("data"), temp.path().to_owned())?;
        let state = Arc::new(Fake::default());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/v1", listener.local_addr()?);
        {
            let mut model = app.model.lock().await;
            model.model = "fixture".into();
            model.base_url = Some(url);
            model.api_key = "capability-test-key".into();
            model.reasoning_effort = Some("high".into());
        }
        let server = tokio::spawn({
            let state = state.clone();
            async move {
                axum::serve(listener, Router::new().fallback(provider).with_state(state))
                    .await
                    .unwrap()
            }
        });
        Ok((temp, app, state, server))
    }
    async fn done(app: &Arc<Workbench>, id: &str) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let value = app.store.entity("model_capability_check", id)?.unwrap();
                if value["status"] != "running" {
                    return Ok::<_, anyhow::Error>(value);
                }
                tokio::task::yield_now().await
            }
        })
        .await?
    }
    async fn start(app: &Arc<Workbench>, id: &str, features: Value) -> Result<Value> {
        let report = handle(app.clone(), "GET", &[], Value::Null).await?;
        handle(app.clone(),"POST",&["check"],json!({"operation_id":id,"configuration":report["configuration"],"features":features,"max_output_tokens":128,"max_seconds":2,"reviewed":true})).await
    }
    #[tokio::test]
    async fn explicit_checks_validate_each_protocol_and_never_assume_200_support() -> Result<()> {
        let (_temp, app, state, server) = fixture().await?;
        let report = handle(app.clone(), "GET", &[], Value::Null).await?;
        assert_eq!(state.requests.lock().await.len(), 0);
        assert_eq!(report["features"]["tools"]["status"], "unknown");
        for protocol in ["chat", "responses"] {
            app.model.lock().await.protocol = protocol.into();
            app.model.lock().await.chat_output_tokens_field = "max_completion_tokens".into();
            let id = format!("probe-{protocol}");
            start(
                &app,
                &id,
                json!([
                    "text",
                    "tools",
                    "structured",
                    "streaming",
                    "reasoning",
                    "images"
                ]),
            )
            .await?;
            let result = done(&app, &id).await?;
            for feature in ["text", "tools", "structured", "streaming", "reasoning"] {
                assert_eq!(result["results"][feature]["status"], "verified", "{result}")
            }
            assert_eq!(
                result["results"]["images"]["status"], "verified",
                "generated image digits must be read from pixels"
            );
            shutdown(&app).await;
            tokio::task::yield_now().await;
        }
        for request in state.requests.lock().await.iter() {
            if request.get("messages").is_some() {
                assert_eq!(request["max_completion_tokens"], 128);
                assert!(request.get("max_tokens").is_none())
            } else {
                assert_eq!(request["max_output_tokens"], 128)
            }
        }
        for protocol in ["chat", "responses"] {
            app.model.lock().await.protocol = protocol.into();
            *state.mode.lock().await = "missing_id".into();
            let id = format!("missing-id-{protocol}");
            start(&app, &id, json!(["tools"])).await?;
            assert_eq!(
                done(&app, &id).await?["results"]["tools"]["status"],
                "unknown",
                "unpaired 200 tool calls are not usable tool evidence"
            );
            shutdown(&app).await;
            tokio::task::yield_now().await;
        }
        app.model.lock().await.protocol = "chat".into();
        *state.mode.lock().await = "wrong_type".into();
        start(&app, "wrong-tool-type", json!(["tools"])).await?;
        assert_eq!(
            done(&app, "wrong-tool-type").await?["results"]["tools"]["status"],
            "unknown"
        );
        shutdown(&app).await;
        tokio::task::yield_now().await;
        *state.mode.lock().await = "ignore".into();
        start(&app, "ignored", json!(["text", "tools", "streaming"])).await?;
        let result = done(&app, "ignored").await?;
        for feature in ["text", "tools", "streaming"] {
            assert_eq!(result["results"][feature]["status"], "unknown")
        }
        shutdown(&app).await;
        tokio::task::yield_now().await;
        *state.mode.lock().await = "wrong_image".into();
        start(&app, "wrong-image", json!(["images"])).await?;
        assert_eq!(
            done(&app, "wrong-image").await?["results"]["images"]["status"],
            "unknown",
            "200 with wrong OCR is not image evidence"
        );
        assert!(!report.to_string().contains("capability-test-key"));
        assert!(app.store.entities("run")?.is_empty());
        server.abort();
        Ok(())
    }
    #[tokio::test]
    async fn auth_rejection_cancellation_config_change_and_idempotency_are_distinct() -> Result<()>
    {
        let (_temp, app, state, server) = fixture().await?;
        *state.mode.lock().await = "rejected".into();
        let first = start(&app, "rejected", json!(["tools"])).await?;
        assert_eq!(
            done(&app, "rejected").await?["results"]["tools"]["status"],
            "rejected"
        );
        shutdown(&app).await;
        tokio::task::yield_now().await;
        let count = state.requests.lock().await.len();
        let repeated=handle(app.clone(),"POST",&["check"],json!({"operation_id":"rejected","configuration":first["configuration"],"features":["tools"],"max_output_tokens":128,"max_seconds":2})).await?;
        assert_eq!(repeated["status"], "completed");
        assert_eq!(state.requests.lock().await.len(), count);
        *state.mode.lock().await = "auth".into();
        start(&app, "auth", json!(["tools"])).await?;
        assert_eq!(
            done(&app, "auth").await?["results"]["tools"]["status"],
            "error"
        );
        shutdown(&app).await;
        tokio::task::yield_now().await;
        *state.mode.lock().await = "hold".into();
        let before = state.requests.lock().await.len();
        start(&app, "cancelled", json!(["text", "tools"])).await?;
        while state.requests.lock().await.len() == before {
            tokio::task::yield_now().await
        }
        handle(app.clone(), "POST", &["cancelled", "cancel"], json!({})).await?;
        let cancelled = done(&app, "cancelled").await?;
        assert_eq!(cancelled["status"], "cancelled");
        assert_eq!(cancelled["results"]["text"]["status"], "unknown");
        assert_eq!(state.requests.lock().await.len(), before + 1);
        shutdown(&app).await;
        tokio::task::yield_now().await;
        let before = state.requests.lock().await.len();
        start(&app, "changed", json!(["text", "tools"])).await?;
        while state.requests.lock().await.len() == before {
            tokio::task::yield_now().await
        }
        app.model.lock().await.model = "changed-model".into();
        let changed = done(&app, "changed").await?;
        assert_eq!(changed["status"], "cancelled");
        let current = handle(app.clone(), "GET", &[], Value::Null).await?;
        assert_eq!(current["features"]["tools"]["status"], "unknown");
        assert_ne!(current["configuration"], first["configuration"]);
        server.abort();
        Ok(())
    }
    #[test]
    fn image_request_has_only_generated_pixels_and_stream_requires_terminal() -> Result<()> {
        let model = ModelSettings::default();
        let (body, expected) = request(&model, "images", 64)?;
        assert_eq!(expected.len(), 6);
        assert!(!body.to_string().contains(&expected));
        let url = body["messages"][0]["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap();
        let bytes = STANDARD.decode(url.split(',').nth(1).unwrap())?;
        let image = image::load_from_memory(&bytes)?;
        assert_eq!((image.width(), image.height()), (320, 88));
        assert_eq!(
            stream_result(
                b"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n",
                "ok",
                "chat"
            )["status"],
            "unknown"
        );
        Ok(())
    }
}
