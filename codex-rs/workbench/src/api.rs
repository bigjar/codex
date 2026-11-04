use crate::{Workbench, runtime::RunContext, types::RunRequest};
use anyhow::{Result, ensure};
use axum::{
    Router,
    body::{Body, Bytes},
    extract::State,
    http::{Request, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{any, post},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

pub struct ApiError(pub anyhow::Error);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"detail":self.0.to_string()})),
        )
            .into_response()
    }
}
impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        Self(e)
    }
}
impl From<reqwest::Error> for ApiError {
    fn from(e: reqwest::Error) -> Self {
        Self(e.into())
    }
}

pub fn router(app: Arc<Workbench>, web: std::path::PathBuf) -> Router {
    let router = Router::new();
    #[cfg(feature = "app-server")]
    let router = router.route(
        "/kernel-callback/{id}",
        post(crate::runtime::app_server::callback),
    );
    #[cfg(feature = "app-server")]
    let router = router.route(
        "/memory-gateway/{id}/responses",
        post(crate::memory_worker::responses)
            .layer(axum::extract::DefaultBodyLimit::max(32_000_000)),
    );
    router
        .route_service(
            "/settings",
            tower_http::services::ServeFile::new(web.join("index.html")),
        )
        .route_service(
            "/settings/{*path}",
            tower_http::services::ServeFile::new(web.join("index.html")),
        )
        .route(
            "/api/remote-relay/{profile}/{generation}/{host}",
            any(crate::remote_hosts::nested::relay),
        )
        .route(
            "/api/remote-relay/{profile}/{generation}/{host}/{*tail}",
            any(crate::remote_hosts::nested::relay),
        )
        .route("/api/{*path}", any(dispatch))
        .route(
            "/gateway/{role}/responses",
            post(crate::gateway::responses).layer(axum::extract::DefaultBodyLimit::max(32_000_000)),
        )
        .fallback_service(
            tower_http::services::ServeDir::new(web).append_index_html_on_directories(true),
        )
        .layer(axum::extract::DefaultBodyLimit::max(8_000_000))
        .layer(axum::middleware::from_fn_with_state(
            app.clone(),
            local_origin,
        ))
        .with_state(app)
}
async fn local_origin(
    State(app): State<Arc<Workbench>>,
    request: Request<Body>,
    next: axum::middleware::Next,
) -> Response {
    if let Some(expected) = request.headers().get("x-workbench-expected-host-id") {
        match crate::navigation::host_identity(&app) {
            Ok(identity) if expected.to_str().ok() == identity["host_id"].as_str() => {}
            _ => {
                return (
                    StatusCode::CONFLICT,
                    axum::Json(json!({"detail":"远端主机身份变化，请重新核对连接"})),
                )
                    .into_response();
            }
        }
    }
    if request.uri().path().starts_with("/api/")
        && let Some(expected) = app.desktop_token.get()
    {
        let provided = request
            .headers()
            .get("x-workbench-desktop-token")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        let matches = provided.len() == expected.len()
            && provided
                .bytes()
                .zip(expected.bytes())
                .fold(0u8, |difference, (a, b)| difference | (a ^ b))
                == 0;
        if !matches {
            return (
                StatusCode::FORBIDDEN,
                axum::Json(json!({"detail":"请从桌面客户端访问"})),
            )
                .into_response();
        }
    }
    let address = app.runtime.address.lock().await.clone();
    if !address.is_empty() {
        let port = address.rsplit(':').next().unwrap_or("");
        let mut allowed = vec![
            address.clone(),
            format!("localhost:{port}"),
            "127.0.0.1:5175".into(),
            "localhost:5175".into(),
        ];
        if app.desktop_token.get().is_some()
            && let Some(origin) = &app.public_origin
        {
            let authority = origin[url::Position::BeforeHost..url::Position::AfterPort].to_owned();
            allowed.push(authority);
        }
        let host = request
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok());
        let origin = request
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok());
        if host.is_some_and(|h| !allowed.iter().any(|a| a == h))
            || origin.is_some_and(|o| {
                !allowed.iter().any(|a| o == format!("http://{a}"))
                    && !app.public_origin.as_ref().is_some_and(|u| {
                        app.desktop_token.get().is_some() && o == u.as_str().trim_end_matches('/')
                    })
            })
        {
            return (
                StatusCode::FORBIDDEN,
                axum::Json(json!({"detail":"请从本机工作台页面访问"})),
            )
                .into_response();
        }
    }
    next.run(request).await
}
async fn dispatch(State(app): State<Arc<Workbench>>, request: Request<Body>) -> Response {
    match handle(app, request).await {
        Ok(response) => response,
        Err(error) => {
            let text = error.to_string();
            let status = if text.contains("正在运行")
                || text.contains("已有运行")
                || text.contains("请等待")
                || text.contains("草稿版本冲突")
                || text.contains("队列版本")
                || text.contains("侧栏版本冲突")
                || text.contains("读态版本冲突")
                || text.contains("删除预览已变化")
                || text.contains("项目移动预览已变化")
            {
                StatusCode::CONFLICT
            } else if text.contains("不存在") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            (status, axum::Json(json!({"detail":text}))).into_response()
        }
    }
}
fn reply(value: Value) -> Response {
    axum::Json(value).into_response()
}
fn browser_thread(app: &Workbench, thread_id: &str, workspace: Option<&str>) -> Result<Value> {
    let thread = app
        .store
        .entity("thread", thread_id)?
        .ok_or_else(|| anyhow::anyhow!("会话不存在"))?;
    ensure!(thread["role"].is_null(), "子任务不能使用浏览器面板");
    ensure!(
        workspace.is_some_and(|id| thread["workspace_id"] == id),
        "浏览器会话不属于当前项目"
    );
    let project = app
        .store
        .entity("project", workspace.unwrap_or_default())?
        .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
    ensure!(
        project["closed"] != true && thread["archived"] != true,
        "项目或会话已关闭"
    );
    Ok(thread)
}
fn browser_busy(app: &Workbench, thread_id: &str) -> Result<bool> {
    Ok(app
        .store
        .runs(Some(thread_id))?
        .iter()
        .any(|run| matches!(run["status"].as_str(), Some("running" | "waiting"))))
}
async fn handle(app: Arc<Workbench>, request: Request<Body>) -> Result<Response> {
    let method = request.method().as_str().to_string();
    let path = request
        .uri()
        .path()
        .trim_start_matches("/api/")
        .trim_end_matches('/')
        .to_string();
    let query: HashMap<String, String> =
        url::form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
            .into_owned()
            .collect();
    let body_limit = if path.starts_with("remote-handoff/") || path.contains("/remote-handoff/") {
        16_000_000
    } else if path.ends_with("/dev/media/transcribe") || path.ends_with("/dev/dictation") {
        14_000_000
    } else {
        8_000_000
    };
    let bytes = axum::body::to_bytes(request.into_body(), body_limit).await?;
    let body: Value = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&bytes)?
    };
    let decoded = path
        .split('/')
        .map(|part| {
            percent_encoding::percent_decode_str(part)
                .decode_utf8()
                .map(std::borrow::Cow::into_owned)
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let parts: Vec<_> = decoded.iter().map(String::as_str).collect();
    match (method.as_str(), parts.as_slice()) {
        ("GET", ["host-identity"]) => Ok(reply(crate::navigation::host_identity(&app)?)),
        #[cfg(feature = "app-server")]
        (_, ["threads", id, "remote-handoff", rest @ ..]) => Ok(reply(
            crate::runtime::app_server::workflows::remote::handle(app, id, &method, rest, body)
                .await?,
        )),
        #[cfg(feature = "app-server")]
        (_, ["remote-handoff", rest @ ..]) => Ok(reply(
            crate::runtime::app_server::workflows::remote::receive(app, &method, rest, body)
                .await?,
        )),
        ("POST", ["threads"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            let project = body["workspace_id"].as_str().unwrap_or("default");
            let scope = crate::workspace::Scope::resolve(&app, project, "")?;
            crate::workspace::project_roots::check_reviewed_scope(&app, &scope, &body)?;
            let id = body["id"]
                .as_str()
                .filter(|id| crate::types::valid_id(id))
                .ok_or_else(|| anyhow::anyhow!("聊天标识无效"))?;
            ensure!(
                app.store.entity("deleted_thread", id)?.is_none(),
                "聊天已永久删除，不存在可恢复的会话"
            );
            if let Some(thread) = app.store.entity("thread", id)? {
                ensure!(thread["workspace_id"] == project, "聊天已绑定其他项目");
                return Ok(reply(thread));
            }
            let thread = json!({"id":id,"title":"新聊天","pending_title":true,"workspace_id":scope.project,"isolation":"shared","created_at":crate::types::now(),"updated_at":crate::types::now(),"pinned":false,"archived":false});
            app.store.put("thread", id, thread.clone())?;
            Ok(reply(thread))
        }
        (_, ["computer-history", rest @ ..]) => {
            let query = serde_json::to_value(&query)?;
            Ok(reply(
                crate::computer_history::handle(app, &method, rest, &body, &query).await?,
            ))
        }
        (_, ["remote-hosts", rest @ ..]) => Ok(reply(
            crate::remote_hosts::handle(app, &method, rest, body).await?,
        )),
        ("GET" | "POST", ["remote-bootstrap", "model-settings"]) => Ok(reply(
            crate::remote_hosts::bootstrap_model_settings(app, &method, &body).await?,
        )),
        ("GET", ["threads", "search"]) => Ok(reply(crate::navigation::search(
            &app,
            query.get("q").map(String::as_str).unwrap_or(""),
            query
                .get("limit")
                .map(|v| v.parse::<usize>())
                .transpose()?
                .unwrap_or(50),
        )?)),
        ("GET", ["runtime", "sidebar"]) => Ok(reply(crate::navigation::sidebar(&app)?)),
        ("GET", ["runtime", "attention"]) => Ok(reply(crate::navigation::attention(&app)?)),
        ("GET" | "PUT", ["runtime", "media-settings"]) => {
            Ok(reply(crate::media::settings(&app, &method, &body).await?))
        }
        ("PUT", ["runtime", "sidebar"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            Ok(reply(crate::navigation::save_sidebar(&app, &body)?))
        }
        ("GET", ["computer", thread_id]) => {
            browser_thread(
                &app,
                thread_id,
                query.get("workspace_id").map(String::as_str),
            )?;
            let mut response = reply(app.computer.panel(thread_id).await?);
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("no-store"),
            );
            Ok(response)
        }
        ("POST", ["browser", thread_id, "images"]) => {
            let thread = browser_thread(&app, thread_id, body["workspace_id"].as_str())?;
            let scope = crate::workspace::Scope::resolve(
                &app,
                thread["workspace_id"].as_str().unwrap_or(""),
                thread_id,
            )?;
            Ok(reply(
                crate::image_search::handle(app, &scope, &body).await?,
            ))
        }
        ("POST", ["computer", thread_id, "reference"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            let thread = browser_thread(&app, thread_id, body["workspace_id"].as_str())?;
            let scope = crate::workspace::Scope::resolve(
                &app,
                thread["workspace_id"].as_str().unwrap_or(""),
                thread_id,
            )?;
            Ok(reply(
                crate::computer::reference_payload(&app, &scope, &body).await?,
            ))
        }
        ("POST", ["computer", thread_id, operation]) => {
            let _gate = app.configuration_gate.acquire().await?;
            browser_thread(&app, thread_id, body["workspace_id"].as_str())?;
            ensure!(
                !browser_busy(&app, thread_id)?,
                "会话正在运行，请等待结束后操作桌面面板"
            );
            let value = match *operation {
                "frontmost" => app.computer.inspect_frontmost(thread_id).await?,
                "allow" => {
                    app.computer
                        .configure_access(&app, thread_id, &body)
                        .await?
                }
                "permissions" => {
                    ensure!(
                        body.get("automatic").is_none() || body["automatic"].is_boolean(),
                        "automatic 必须为布尔值"
                    );
                    app.computer
                        .permissions(body["automatic"].as_bool().unwrap_or(false))
                        .await?
                }
                "snapshot" => {
                    ensure!(
                        body.get("window_id").is_none() || body["window_id"].as_u64().is_some(),
                        "窗口 ID 无效"
                    );
                    app.computer
                        .inspect(
                            thread_id,
                            body["app_id"].as_str().unwrap_or(""),
                            body["window_id"].as_u64(),
                        )
                        .await?
                }
                "acknowledge" => app.computer.acknowledge(&app, thread_id).await?,
                _ => anyhow::bail!("桌面面板操作不存在"),
            };
            Ok(reply(value))
        }
        (
            "GET",
            [
                "runtime",
                "projects",
                id,
                "dev",
                "artifacts",
                "html-preview",
            ],
        ) => {
            let scope = crate::workspace::Scope::resolve(
                &app,
                id,
                query.get("thread_id").map(String::as_str).unwrap_or(""),
            )?;
            let (html, csp) =
                crate::artifacts::html_preview(&app, &scope, &serde_json::to_value(&query)?)?;
            let mut response = html.into_response();
            let h = response.headers_mut();
            h.insert(
                header::CONTENT_TYPE,
                axum::http::HeaderValue::from_static("text/html; charset=utf-8"),
            );
            h.insert(
                header::CONTENT_SECURITY_POLICY,
                axum::http::HeaderValue::from_str(&csp)?,
            );
            h.insert(
                header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("no-store"),
            );
            h.insert(
                header::X_CONTENT_TYPE_OPTIONS,
                axum::http::HeaderValue::from_static("nosniff"),
            );
            Ok(response)
        }
        (_, ["runtime", "projects", id, "dev", rest @ ..]) => {
            let value = crate::workspace::handle(app, &method, id, rest, &query, body).await?;
            let mut response = reply(value);
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("no-store"),
            );
            Ok(response)
        }
        ("GET", ["health"]) => Ok(reply(
            json!({"status":"ok","graph":"codex_app_server","kernel":{"embedded":false,"app_server":cfg!(feature="app-server"),"transport":"stdio"},"model":app.model.lock().await.public(),"js_runtime":app.runtime.js.status(),"node_repl":app.runtime.node_repl.status(),"execution_modes":["native","ptc"],"permissions":["read-only","workspace-write","full-access"],"memory":{"configured":true,"checkpointer":"Codex + SQLite"}}),
        )),
        ("GET", ["browser", thread_id]) => {
            let thread = browser_thread(
                &app,
                thread_id,
                query.get("workspace_id").map(String::as_str),
            )?;
            let session = crate::types::sha(
                format!(
                    "{}:{thread_id}",
                    thread["workspace_id"].as_str().unwrap_or("default")
                )
                .as_bytes(),
            );
            let mut response = app
                .browser
                .view(
                    &session,
                    query.get("after").and_then(|value| value.parse().ok()),
                    query.get("tab_id").map(String::as_str),
                )
                .await?;
            response["result"]["busy"] = json!(browser_busy(&app, thread_id)?);
            let mut response = reply(response);
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("no-store"),
            );
            Ok(response)
        }
        (
            "POST",
            [
                "browser",
                thread_id,
                operation @ ("control" | "downloads" | "capture" | "profile" | "external"
                | "selection"),
            ],
        ) => {
            let _gate = app.configuration_gate.acquire().await?;
            let thread = browser_thread(&app, thread_id, body["workspace_id"].as_str())?;
            let session = crate::types::sha(
                format!(
                    "{}:{thread_id}",
                    thread["workspace_id"].as_str().unwrap_or("default")
                )
                .as_bytes(),
            );
            match *operation {
                "external" => {
                    ensure!(
                        !browser_busy(&app, thread_id)?,
                        "请等待运行结束后连接外部浏览器"
                    );
                    Ok(reply(app.browser.external(&session, &body).await?))
                }
                "selection" => {
                    let view = body["view_id"]
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("缺少画面标识"))?;
                    let selected = app.browser.selection(&session, view).await?;
                    ensure!(selected["ok"] == true, "页面选区不可用");
                    let scope = crate::workspace::Scope::resolve(
                        &app,
                        thread["workspace_id"].as_str().unwrap_or(""),
                        thread_id,
                    )?;
                    use base64::Engine;
                    let created = crate::attachments::create(&app,&scope,&json!({"files":[{"name":"browser-selection.json","data":base64::engine::general_purpose::STANDARD.encode(selected["result"].to_string().as_bytes())}]})).await?;
                    Ok(reply(
                        json!({"ok":true,"attachment":created["attachments"][0]}),
                    ))
                }
                "control" => {
                    let action = body["action"].as_str().unwrap_or("");
                    if action == "release" {
                        ensure!(
                            !browser_busy(&app, thread_id)?,
                            "请等待当前运行结束后交还浏览器"
                        );
                    }
                    let result = app.browser.control(&session, action).await?;
                    if action == "takeover" {
                        for run in app
                            .store
                            .active_runs()?
                            .iter()
                            .filter(|r| r["thread_id"] == *thread_id)
                        {
                            app.cancel_run(run["id"].as_str().unwrap_or("")).await?;
                        }
                    }
                    Ok(reply(result))
                }
                "downloads" => {
                    let action = body["action"].as_str().unwrap_or("list");
                    if action == "delete" {
                        ensure!(!browser_busy(&app, thread_id)?, "请等待运行结束后删除下载");
                    }
                    Ok(reply(
                        app.browser
                            .downloads(&session, action, body["download_id"].as_str())
                            .await?,
                    ))
                }
                "profile" => {
                    ensure!(
                        !browser_busy(&app, thread_id)?,
                        "请等待运行结束后清理登录状态"
                    );
                    ensure!(body["action"] == "clear", "登录状态动作无效");
                    let input = body["input_id"]
                        .as_str()
                        .filter(|s| crate::types::valid_id(s))
                        .ok_or_else(|| anyhow::anyhow!("缺少操作标识"))?;
                    Ok(reply(app.browser.clear_profile(&session, input).await?))
                }
                _ => {
                    let view = body["view_id"]
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("缺少画面标识"))?;
                    let seq = body["frame_seq"]
                        .as_u64()
                        .ok_or_else(|| anyhow::anyhow!("缺少画面序号"))?;
                    let frame = app.browser.capture_view(&session, view, seq).await?;
                    ensure!(
                        frame["ok"] == true && frame["result"]["image"].is_string(),
                        "画面快照不可用"
                    );
                    let scope = crate::workspace::Scope::resolve(
                        &app,
                        thread["workspace_id"].as_str().unwrap_or(""),
                        thread_id,
                    )?;
                    let created = crate::attachments::create(&app,&scope,&json!({"files":[{"name":format!("browser-frame-{seq}.jpg"),"data":frame["result"]["image"]}]})).await?;
                    Ok(reply(
                        json!({"ok":true,"attachment":created["attachments"][0],"source":{"url":frame["result"]["url"],"view_id":view,"frame_seq":seq}}),
                    ))
                }
            }
        }
        ("POST", ["browser", thread_id, "input"]) => {
            let _guard = app.configuration_gate.acquire().await?;
            let thread = browser_thread(&app, thread_id, body["workspace_id"].as_str())?;
            ensure!(
                !browser_busy(&app, thread_id)?,
                "模型正在运行，浏览器暂时仅可预览；请等待任务结束"
            );
            let input_id = body["input_id"]
                .as_str()
                .filter(|id| {
                    !id.is_empty()
                        && id.len() <= 100
                        && id
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                })
                .ok_or_else(|| anyhow::anyhow!("浏览器输入 ID 无效"))?;
            let record_id = crate::types::sha(format!("{thread_id}:{input_id}").as_bytes());
            let fingerprint = crate::types::sha(body.to_string().as_bytes());
            if let Some(record) = app.store.entity("browser_input", &record_id)? {
                if record["fingerprint"].is_string() {
                    ensure!(
                        record["fingerprint"] == fingerprint,
                        "重复浏览器输入 ID 的内容不一致"
                    );
                }
                ensure!(
                    record["status"] == "completed",
                    "此浏览器操作已发送但结果未知，请检查页面，不要重试"
                );
                return Ok(reply(record["response"].clone()));
            }
            let action = body["action"].as_str().unwrap_or("").to_string();
            ensure!(
                [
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
                    "upload"
                ]
                .contains(&action.as_str()),
                "不支持的浏览器操作"
            );
            let session = crate::types::sha(
                format!(
                    "{}:{thread_id}",
                    thread["workspace_id"].as_str().unwrap_or("default")
                )
                .as_bytes(),
            );
            // Store identity/status only: never persist passwords, typed text or frames.
            let mut record = json!({"fingerprint":if action=="upload"{json!(fingerprint)}else{Value::Null},"id":record_id,"thread_id":thread_id,"action":action,"status":"sent","created_at":crate::types::now()});
            let mut body = body;
            if action == "upload" {
                let scope = crate::workspace::Scope::resolve(
                    &app,
                    thread["workspace_id"].as_str().unwrap_or("default"),
                    thread_id,
                )?;
                body["files"] = crate::browser_media::uploads(&app, &scope, &body).await?;
                body.as_object_mut().map(|o| o.remove("paths"));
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
                    record["response"] = json!({"ok":value["ok"],"result":{"open":value["result"]["open"]},"error":if value["ok"]==false{json!("此前浏览器操作失败，请查看页面")}else{Value::Null}});
                    app.store.put("browser_input", &record_id, record)?;
                    Ok(reply(value))
                }
                Err(error) => {
                    record["status"] = json!("unknown");
                    app.store.put("browser_input", &record_id, record)?;
                    Err(error)
                }
            }
        }
        (_, ["model-capabilities", rest @ ..]) => Ok(reply(
            crate::model_capabilities::handle(app, &method, rest, body).await?,
        )),
        ("GET", ["model-settings"]) => Ok(reply(app.model.lock().await.public())),
        (_, ["composer-predictions", rest @ ..]) => {
            let payload = if method == "GET" {
                serde_json::to_value(&query)?
            } else {
                body
            };
            Ok(reply(
                crate::composer_predictions::handle(app, &method, rest, payload).await?,
            ))
        }
        ("PUT", ["model-settings"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            ensure!(!app.store.busy()?, "请等待运行结束后修改模型配置");
            #[cfg(feature = "app-server")]
            app.memory_worker.stop("修改模型配置").await?;
            let mut current = app.model.lock().await;
            let next = current.updated(body)?;
            next.save(&app.data)?;
            *current = next;
            Ok(reply(current.public()))
        }
        (_, ["threads", id, "inputs", rest @ ..]) => Ok(reply(
            crate::messaging::handle(app, id, &method, rest, body).await?,
        )),
        #[cfg(feature = "app-server")]
        (_, ["threads", id, "workflow", rest @ ..]) => Ok(reply(
            crate::runtime::app_server::workflows::handle(app, id, &method, rest, body).await?,
        )),
        #[cfg(feature = "app-server")]
        ("GET", ["runtime", "sessions"]) => Ok(reply(
            crate::runtime::app_server::sessions::list(
                &app,
                query.get("cursor").cloned(),
                query
                    .get("limit")
                    .map(|v| v.parse::<u32>())
                    .transpose()?
                    .unwrap_or(50),
                query.get("archived").is_some_and(|v| v == "true"),
            )
            .await?,
        )),
        #[cfg(feature = "app-server")]
        ("GET", ["threads", id, "session"]) => Ok(reply(
            crate::runtime::app_server::sessions::read(
                &app,
                id,
                query.get("cursor").cloned(),
                query
                    .get("limit")
                    .map(|v| v.parse::<u32>())
                    .transpose()?
                    .unwrap_or(20),
            )
            .await?,
        )),
        #[cfg(feature = "app-server")]
        ("GET", ["threads", id, "read-state"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            ensure!(app.store.entity("thread", id)?.is_some(), "聊天不存在");
            crate::runtime::app_server::lifecycle::refresh_read_states(
                &app,
                &[id.to_string()],
                true,
            )
            .await?;
            Ok(reply(crate::runtime::app_server::lifecycle::read_state(
                &app, id,
            )?))
        }
        #[cfg(feature = "app-server")]
        ("POST", ["threads", id, "project", "preview"]) => Ok(reply(
            crate::runtime::app_server::lifecycle::move_preview(app, id, body).await?,
        )),
        #[cfg(feature = "app-server")]
        ("POST", ["threads", id, "project"]) => Ok(reply(
            crate::runtime::app_server::lifecycle::move_project(app, id, body).await?,
        )),
        #[cfg(feature = "app-server")]
        ("GET", ["threads", id, "project", "operations", op]) => Ok(reply(
            crate::runtime::app_server::lifecycle::move_operation(&app, id, op)?,
        )),
        #[cfg(feature = "app-server")]
        ("POST", ["threads", id, "read-state"]) => Ok(reply(
            crate::runtime::app_server::lifecycle::update_read_state(app, id, body).await?,
        )),
        #[cfg(feature = "app-server")]
        ("POST", ["threads", id, "delete", "preview"]) => Ok(reply(
            crate::runtime::app_server::lifecycle::delete_preview(app, id).await?,
        )),
        #[cfg(feature = "app-server")]
        ("GET", ["threads", id, "delete", "operations", operation]) => Ok(reply(
            crate::runtime::app_server::lifecycle::delete_operation(&app, id, operation)?,
        )),
        #[cfg(feature = "app-server")]
        ("DELETE", ["threads", id]) => Ok(reply(
            crate::runtime::app_server::lifecycle::delete_thread(app, id, body).await?,
        )),
        ("GET", ["threads"]) => {
            #[cfg(feature = "app-server")]
            let _gate = app.configuration_gate.acquire().await?;
            let mut threads = app
                .store
                .entities("thread")?
                .into_iter()
                .filter(|t| t["role"].is_null())
                .collect::<Vec<_>>();
            threads.sort_by(|a, b| {
                b["updated_at"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(a["updated_at"].as_str().unwrap_or(""))
            });
            let runs = app.store.active_runs()?;
            #[cfg(feature = "app-server")]
            crate::runtime::app_server::lifecycle::refresh_read_states(
                &app,
                &threads
                    .iter()
                    .filter_map(|t| t["id"].as_str().map(str::to_owned))
                    .collect::<Vec<_>>(),
                false,
            )
            .await?;
            for thread in &mut threads {
                #[cfg(feature = "app-server")]
                {
                    thread["read_state"] = crate::runtime::app_server::lifecycle::read_state(
                        &app,
                        thread["id"].as_str().unwrap_or(""),
                    )?["read_state"]
                        .clone();
                    thread["kernel_session"] = crate::runtime::app_server::sessions::cached(
                        &app,
                        thread["id"].as_str().unwrap_or(""),
                    )?;
                }
                if let Some(run) = runs.iter().find(|run| {
                    run["thread_id"] == thread["id"]
                        && matches!(run["status"].as_str(), Some("running" | "waiting"))
                }) {
                    thread["active_run"] = json!({"id":run["id"],"status":run["status"]});
                }
            }
            Ok(reply(json!({"threads":threads})))
        }
        ("GET", ["threads", id]) => {
            #[cfg(feature = "app-server")]
            let _gate = app.configuration_gate.acquire().await?;
            let thread = app
                .store
                .entity("thread", id)?
                .ok_or_else(|| anyhow::anyhow!("会话不存在"))?;
            #[cfg(feature = "app-server")]
            let mut thread = thread;
            #[cfg(feature = "app-server")]
            {
                crate::runtime::app_server::lifecycle::refresh_read_states(
                    &app,
                    &[id.to_string()],
                    false,
                )
                .await?;
                thread["read_state"] = crate::runtime::app_server::lifecycle::read_state(&app, id)?
                    ["read_state"]
                    .clone();
            }
            let mut messages = app.store.conversation_messages(id)?;
            for message in &mut messages {
                if message["role"] == "user" {
                    message["attachments"] = app
                        .store
                        .run(message["run_id"].as_str().unwrap_or(""))?["request"]["attachments"]
                        .clone();
                }
                if message["role"] == "assistant" {
                    let rid = message["run_id"].as_str().unwrap_or("").to_string();
                    let run = app.store.run(&rid)?;
                    let elapsed = chrono::DateTime::parse_from_rfc3339(
                        run["updated_at"].as_str().unwrap_or(""),
                    )? - chrono::DateTime::parse_from_rfc3339(
                        run["created_at"].as_str().unwrap_or(""),
                    )?;
                    message["elapsed_ms"] = json!(elapsed.num_milliseconds().max(0));
                    message["delivery"] = app
                        .store
                        .entity("run_delivery", &rid)?
                        .unwrap_or(Value::Null);
                    message["run_trace"] = json!({"events":app.store.events(&rid,-1)?,"notes":[],"tools":[],"outputs":[]});
                }
            }
            if let Some(imported) = app.store.entity("imported_transcript", id)? {
                let mut prefix = imported["messages"].as_array().cloned().unwrap_or_default();
                for (index, message) in prefix.iter_mut().enumerate() {
                    message["id"] = json!(-1 - (index as i64));
                    message["run_id"] = Value::Null;
                    message["imported"] = json!(true);
                }
                prefix.append(&mut messages);
                messages = prefix;
            }
            let latest = app.store.runs(Some(id))?.into_iter().next();
            let active = latest
                .as_ref()
                .filter(|run| matches!(run["status"].as_str(), Some("running" | "waiting")))
                .cloned();
            if let Some(run) = &active {
                messages.retain(|message| {
                    message["run_id"] != run["id"] || message["role"] != "assistant"
                });
            }
            #[cfg(feature = "app-server")]
            let native = crate::runtime::app_server::sessions::cached(&app, id)?;
            #[cfg(feature = "app-server")]
            let mut options =
                crate::runtime::app_server::workflows::options(&app, id, latest.as_ref())?;
            #[cfg(not(feature = "app-server"))]
            let native = Value::Null;
            #[cfg(not(feature = "app-server"))]
            let mut options = latest
                .as_ref()
                .map(|r| r["request"].clone())
                .unwrap_or(Value::Null);
            if let Some(options) = options.as_object_mut() {
                options.remove("operation");
                // A reviewed directory fence belongs to one submission, not
                // reusable chat defaults after a handoff or directory change.
                options.remove("expected_workspace");
                options.remove("expected_project_fingerprint");
            }
            Ok(reply(
                json!({"kernel_session":native,"thread":thread,"messages":messages,"active_run":active,"run_options":options,"memory":{"summary_count":0,"context_messages":messages.len()}}),
            ))
        }
        ("POST", ["runs", "stream"]) => {
            let request: RunRequest = serde_json::from_value(body)?;
            let rid = app.start_run(request, None).await?;
            let mut response = stream(app, &rid, -1);
            response.headers_mut().insert(
                "x-workbench-run-id",
                axum::http::HeaderValue::from_str(&rid)?,
            );
            Ok(response)
        }
        ("GET", ["runs"]) => {
            if let Some(thread) = query.get("thread_id") {
                ensure!(app.store.entity("thread", thread)?.is_some(), "聊天不存在");
            }
            let runs = app
                .store
                .runs(query.get("thread_id").map(String::as_str))?
                .into_iter()
                .map(|mut r| {
                    r["usage"] = json!(r["usage"].to_string());
                    r
                })
                .collect::<Vec<_>>();
            Ok(reply(json!({"runs":runs})))
        }
        ("GET", ["runs", id]) => {
            let mut run = app.store.run(id)?;
            run["hook_phases"] = json!(
                app.store
                    .entities("plugin_hook_phase")?
                    .into_iter()
                    .filter(|p| p["run_id"] == *id)
                    .collect::<Vec<_>>()
            );
            run["model_hooks"] = json!(
                app.store
                    .entities("plugin_hook_model")?
                    .into_iter()
                    .filter(|r| r["run_id"] == *id)
                    .collect::<Vec<_>>()
            );
            run["async_hooks"] = json!(
                app.store
                    .entities("plugin_hook_async")?
                    .into_iter()
                    .filter(|p| p["run_id"] == *id)
                    .collect::<Vec<_>>()
            );
            run["interactions"] = json!(
                app.store
                    .entities("interaction")?
                    .into_iter()
                    .filter(|i| i["run_id"] == *id && i["status"] == "pending")
                    .collect::<Vec<_>>()
            );
            Ok(reply(run))
        }
        ("GET", ["runs", id, "events"]) => {
            app.store.run(id)?;
            Ok(stream(
                app,
                id,
                query
                    .get("after")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(-1),
            ))
        }
        ("POST", ["runs", id, "hook-jobs", job, "context"]) => Ok(reply(
            crate::plugin_hooks::asynchronous::prepare_context(&app, id, job, &body)?,
        )),
        ("POST", ["runs", id, "hook-jobs", job, "cancel"]) => {
            app.store.run(id)?;
            Ok(reply(
                crate::plugin_hooks::asynchronous::cancel(&app, id, job).await?,
            ))
        }
        ("POST", ["runs", id, "cancel"]) => {
            app.cancel_run(id).await?;
            Ok(reply(json!({"cancelled":true})))
        }
        ("POST", ["runs", id, "resume"]) => {
            let rid = app.resume_run(id, body["budget_tokens"].as_u64()).await?;
            Ok(reply(json!({"run_id":rid})))
        }
        ("POST", ["mcp-apps", id, "network-policy"]) => {
            Ok(reply(crate::mcp_apps::approve_network(&app, id, &body)?))
        }
        ("POST", ["mcp-apps", id, "device-permissions"]) => Ok(reply(
            crate::mcp_apps::approve_device_permissions(app, id, &body).await?,
        )),
        ("POST", ["mcp-apps", id, "device-view"]) => Ok(reply(
            crate::mcp_apps::create_device_view(app, id, &body).await?,
        )),
        ("GET", ["mcp-apps", id, "device-status"]) => Ok(reply(
            crate::mcp_apps::device_status(&app, id, &serde_json::to_value(&query)?).await?,
        )),
        ("GET", ["mcp-apps", id, "network-policy"]) => Ok(reply(crate::mcp_apps::network_policy(
            &app,
            id,
            &serde_json::to_value(&query)?,
        )?)),
        ("GET", ["mcp-apps", id, "proxy"]) => {
            let (html, csp) =
                crate::mcp_apps::proxy_html(&app, id, &serde_json::to_value(&query)?)?;
            let mut response = html.into_response();
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                axum::http::HeaderValue::from_static("text/html; charset=utf-8"),
            );
            response.headers_mut().insert(
                header::CONTENT_SECURITY_POLICY,
                axum::http::HeaderValue::from_str(&csp)?,
            );
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("no-store"),
            );
            Ok(response)
        }
        ("GET", ["mcp-apps"]) => Ok(reply(
            crate::mcp_apps::api(
                &app,
                &method,
                None,
                None,
                &json!({"project_id":query.get("project_id"),"thread_id":query.get("thread_id")}),
            )
            .await?,
        )),
        ("POST", ["mcp-apps", id, action]) => Ok(reply(
            crate::mcp_apps::api(&app, &method, Some(id), Some(action), &body).await?,
        )),
        ("GET" | "POST" | "PATCH", ["elicitations", id]) => {
            let scope = if method == "GET" {
                json!({"run_id":query.get("run_id"),"thread_id":query.get("thread_id")})
            } else {
                body
            };
            Ok(reply(
                crate::mcp_elicitation::handle(&app, &method, id, &scope).await?,
            ))
        }
        ("GET" | "DELETE", ["threads", id, "permissions"]) => {
            app.store
                .entity("thread", id)?
                .ok_or_else(|| anyhow::anyhow!("聊天不存在"))?;
            if method == "DELETE" {
                app.runtime.permissions.revoke(id)?;
                app.store.put(
                    "permission_revocation",
                    &crate::types::id("revocation"),
                    json!({"thread_id":id,"at":crate::types::now()}),
                )?;
            }
            Ok(reply(app.runtime.permissions.list(id)?))
        }
        ("POST", ["approvals", id]) | ("POST", ["questions", id]) => {
            let interaction = app
                .store
                .entity("interaction", id)?
                .filter(|v| v["status"] == "pending")
                .ok_or_else(|| anyhow::anyhow!("交互不存在或已结束"))?;
            let question = parts[0] == "questions";
            ensure!(
                interaction["kind"]
                    == if question {
                        "user_question"
                    } else {
                        "approval_request"
                    },
                "交互类型不匹配"
            );
            if question {
                crate::interaction_tools::response(&interaction["payload"]["questions"], &body)?;
            } else {
                crate::permissions::validate_response(&interaction, &body)?;
            }
            let sender = app
                .runtime
                .interactions
                .lock()
                .await
                .remove(*id)
                .ok_or_else(|| anyhow::anyhow!("交互已中断，请恢复任务"))?;
            sender
                .send(body)
                .map_err(|_| anyhow::anyhow!("交互已结束"))?;
            Ok(reply(json!({"resolved":true})))
        }
        ("GET", ["runtime", "projects"]) => {
            let threads = app.store.entities("thread")?;
            let projects = app
                .store
                .entities("project")?
                .into_iter()
                .map(|mut p| {
                    p["permission_preset"] = crate::workspace::project_permissions::read(&p);
                    if !p["folders"].is_array() {
                        p["folders"] = json!([{"id":"primary","path":p["path"]}]);
                        p["primary_folder_id"] = json!("primary");
                    }
                    p["archived_count"] = json!(
                        threads
                            .iter()
                            .filter(|t| t["workspace_id"] == p["id"] && t["archived"] == true)
                            .count()
                    );
                    p["available"] = json!(
                        p["path"]
                            .as_str()
                            .is_some_and(|s| std::path::Path::new(s).is_dir())
                    );
                    p
                })
                .collect::<Vec<_>>();
            Ok(reply(json!({"projects":projects})))
        }
        ("POST", ["runtime", "projects", "projectless"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            Ok(reply(crate::workspace::projectless(&app)?))
        }
        ("PATCH", ["runtime", "projects", id, "permissions"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            Ok(reply(crate::workspace::project_permissions::save(
                &app, id, &body,
            )?))
        }
        ("POST", ["runtime", "projects"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            let raw = body["path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("请输入项目路径"))?;
            ensure!(
                std::path::Path::new(raw).is_absolute(),
                "项目路径必须是绝对路径"
            );
            let root = std::fs::canonicalize(raw)?;
            ensure!(root.is_dir(), "项目必须是文件夹");
            ensure!(!root.starts_with(&app.data), "不能将运行数据作为项目目录");
            let existing = app
                .store
                .entities("project")?
                .into_iter()
                .find(|v| v["path"].as_str() == root.to_str());
            let mut item=existing.unwrap_or_else(||json!({"id":crate::types::id("project"),"name":root.file_name().unwrap_or_default().to_string_lossy(),"path":root,"description":"","pinned":false,"section":"","available":true}));
            crate::workspace::project_roots::configure(&app, &mut item, &body).await?;
            item["closed"] = json!(false);
            let id = item["id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("项目标识无效"))?
                .to_string();
            app.store.put("project", &id, item.clone())?;
            Ok(reply(item))
        }
        ("POST", ["runtime", "projects", "pick"]) => {
            #[cfg(target_os = "macos")]
            {
                let result = tokio::process::Command::new("osascript")
                    .args([
                        "-e",
                        "POSIX path of (choose folder with prompt \"选择 Agent 项目文件夹\")",
                    ])
                    .output()
                    .await?;
                Ok(reply(if result.status.success() {
                    json!({"path":String::from_utf8_lossy(&result.stdout).trim()})
                } else {
                    json!({"cancelled":true})
                }))
            }
            #[cfg(not(target_os = "macos"))]
            anyhow::bail!("请手动输入项目目录")
        }
        ("PATCH", ["runtime", "projects", id]) => {
            let _gate = app.configuration_gate.acquire().await?;
            let mut item = app
                .store
                .entity("project", id)?
                .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
            crate::workspace::project_roots::configure(&app, &mut item, &body).await?;
            for key in ["name", "description", "pinned", "section"] {
                if let Some(value) = body.get(key) {
                    item[key] = value.clone();
                }
            }
            ensure!(
                item["name"].as_str().is_some_and(|s| !s.trim().is_empty()),
                "项目名不能为空"
            );
            app.store.put("project", id, item)?;
            Ok(reply(json!({"saved":true})))
        }
        ("DELETE", ["runtime", "projects", id]) => {
            let _gate = app.configuration_gate.acquire().await?;
            let mut p = app
                .store
                .entity("project", id)?
                .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
            p["closed"] = json!(true);
            app.terminals.close_project(id).await;
            app.store.put("project", id, p)?;
            Ok(reply(json!({"closed":true})))
        }
        ("POST", ["runtime", "projects", id, "archive"]) => {
            ensure!(
                !app.store.runs(None)?.iter().any(|r| matches!(
                    r["status"].as_str(),
                    Some("running" | "waiting")
                ) && r["request"]["workspace_id"] == *id),
                "请等待项目运行结束"
            );
            let restore = body["restore"] == true;
            let mut count = 0;
            for t in app.store.entities("thread")? {
                if t["workspace_id"] == *id {
                    let tid = t["id"]
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("会话标识无效"))?
                        .to_string();
                    #[cfg(feature = "app-server")]
                    crate::runtime::app_server::lifecycle::update(
                        app.clone(),
                        &tid,
                        json!({"archived":!restore}),
                    )
                    .await?;
                    #[cfg(not(feature = "app-server"))]
                    {
                        let mut t = t;
                        t["archived"] = json!(!restore);
                        app.store.put("thread", &tid, t)?;
                    }
                    count += 1;
                }
            }
            Ok(reply(json!({"restored":restore,"count":count})))
        }
        ("POST", ["runtime", "projects", id, "reveal"]) => {
            let p = app
                .store
                .entity("project", id)?
                .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
            #[cfg(target_os = "macos")]
            ensure!(
                tokio::process::Command::new("open")
                    .arg(p["path"].as_str().unwrap_or(""))
                    .status()
                    .await?
                    .success(),
                "打开目录失败"
            );
            #[cfg(not(target_os = "macos"))]
            anyhow::bail!("此入口仅支持 macOS");
            Ok(reply(json!({"opened":true})))
        }
        ("GET", ["runtime", "projects", id, "files"]) => {
            let scope = crate::workspace::Scope::resolve(
                &app,
                id,
                query.get("thread_id").map(String::as_str).unwrap_or(""),
            )?;
            Ok(reply(crate::workspace::file_view(
                &app,
                &scope,
                query.get("path").map(String::as_str).unwrap_or("."),
            )?))
        }
        ("PATCH", ["runtime", "threads", id]) => {
            #[cfg(feature = "app-server")]
            return Ok(reply(
                crate::runtime::app_server::lifecycle::update(app.clone(), id, body).await?,
            ));
            #[cfg(not(feature = "app-server"))]
            {
                let mut t = app
                    .store
                    .entity("thread", id)?
                    .ok_or_else(|| anyhow::anyhow!("会话不存在"))?;
                ensure!(
                    !app.store
                        .runs(Some(id))?
                        .iter()
                        .any(|r| matches!(r["status"].as_str(), Some("running" | "waiting"))),
                    "请等待会话运行结束"
                );
                for key in ["pinned", "archived"] {
                    if let Some(v) = body.get(key) {
                        t[key] = v.clone();
                    }
                }
                app.store.put("thread", id, t)?;
                Ok(reply(json!({"saved":true})))
            }
        }
        ("GET", ["runtime", "options"]) => {
            let catalog = app
                .model
                .lock()
                .await
                .catalog()?
                .iter()
                .map(crate::config::ModelSettings::public)
                .collect::<Vec<_>>();
            let model = app.model.lock().await.public();
            let mut profiles = app.store.entity("config", "profiles")?.unwrap_or(json!({}));
            if let Some(profiles) = profiles.as_object_mut() {
                profiles.retain(|role, _| matches!(role.as_str(), "main" | "review"));
            }
            let roles:Value=["main","review"].into_iter().map(|role|(role.to_string(),json!({"model":profiles[role]["model"].as_str().unwrap_or(model["model"].as_str().unwrap_or(""))}))).collect();
            Ok(reply(
                json!({"workspaces":app.store.entities("project")?.iter().map(|p|json!({"id":p["id"],"path":p["path"]})).collect::<Vec<_>>(),"profiles":profiles,"models":{"roles":roles,"catalog":catalog}}),
            ))
        }
        ("GET", ["runtime", "activity"]) => Ok(reply(app.store.activity()?)),
        ("GET", ["runtime", "voice-targets"]) => Ok(reply(
            crate::media::voice_targets::read(&app, &query).await?,
        )),
        ("GET" | "POST", ["runtime", "voice-lease"]) => Ok(reply(
            crate::media::voice_lease::handle(&app, &method, &body).await?,
        )),
        ("PUT", ["runtime", "profiles"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            ensure!(!app.store.busy()?, "请等待运行结束");
            ensure!(
                body.as_object()
                    .is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "main" | "review"))),
                "角色配置无效"
            );
            ensure!(
                body.as_object()
                    .ok_or_else(|| anyhow::anyhow!("配置必须为对象"))?
                    .values()
                    .all(|v| v
                        .as_object()
                        .is_some_and(|o| o.keys().all(|k| k == "model"))
                        && v.get("model").is_none_or(|m| m
                            .as_str()
                            .is_some_and(|s| s.len() <= 200 && !s.chars().any(char::is_control)))),
                "角色模型配置无效"
            );
            app.store.put("config", "profiles", body)?;
            Ok(reply(json!({"saved":true})))
        }
        ("GET", ["runtime", "local-memory"]) => Ok(reply(crate::local_memory::view(&app, None)?)),
        ("PUT", ["runtime", "local-memory"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            ensure!(!app.store.busy()?, "请等待运行结束");
            let settings: crate::local_memory::MemorySettings = serde_json::from_value(body)?;
            settings.validate()?;
            #[cfg(feature = "app-server")]
            app.memory_worker.stop("修改记忆设置").await?;
            let value = crate::local_memory::save_settings(&app, settings)?;
            #[cfg(feature = "app-server")]
            app.memory_worker.changed.notify_one();
            Ok(reply(value))
        }
        #[cfg(feature = "app-server")]
        ("GET", ["runtime", "local-memory", "jobs"]) => {
            Ok(reply(json!({"jobs":app.store.entities("memory_job")?})))
        }
        #[cfg(feature = "app-server")]
        ("POST", ["runtime", "local-memory", "run"]) => Ok(reply(
            json!({"id":crate::memory_worker::trigger(&app).await?}),
        )),
        #[cfg(feature = "app-server")]
        ("POST", ["runtime", "local-memory", "cancel"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            app.memory_worker.stop("用户取消").await?;
            Ok(reply(json!({"cancelled":true})))
        }
        #[cfg(feature = "app-server")]
        ("POST", ["runtime", "local-memory", "reset"]) => {
            ensure!(body["confirmed"] == true, "请先确认删除记忆");
            crate::memory_worker::reset(&app).await?;
            Ok(reply(json!({"deleted":true})))
        }
        ("GET", ["threads", thread, "local-memory"]) => {
            ensure!(crate::types::valid_id(thread), "聊天标识无效");
            Ok(reply(
                crate::local_memory::current_view(&app, thread).await?,
            ))
        }
        ("PUT", ["threads", thread, "local-memory"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            ensure!(crate::types::valid_id(thread), "聊天标识无效");
            let locked = app.store.entity("local_memory_binding", thread)?.is_some()
                || !app.store.runs(Some(thread))?.is_empty();
            ensure!(
                !locked || body.get("use_memories").is_none(),
                "对话开始后无法更改使用记忆选项"
            );
            ensure!(body.is_object(), "记忆偏好必须为对象");
            let mut patch = body.clone();
            if !locked {
                let saved = app
                    .store
                    .entity("local_memory_preferences", thread)?
                    .unwrap_or(json!({}));
                for key in ["use_memories", "generate_memories"] {
                    if body.get(key).is_none()
                        && let Some(value) = saved.get(key)
                    {
                        patch[key] = value.clone();
                    }
                }
            }
            let preferences: crate::local_memory::ChatPreferences = serde_json::from_value(patch)?;
            if locked {
                let mut binding = crate::local_memory::binding(&app, thread)?;
                if let Some(generate) = preferences.generate_memories {
                    #[cfg(feature = "app-server")]
                    {
                        app.memory_worker.stop("修改聊天记忆资格").await?;
                        crate::runtime::memory::set_generation(&app, thread, generate).await?;
                    }
                    binding.generate_memories = generate;
                    app.store.put(
                        "local_memory_binding",
                        thread,
                        serde_json::to_value(binding)?,
                    )?;
                }
                Ok(reply(
                    crate::local_memory::current_view(&app, thread).await?,
                ))
            } else {
                Ok(reply(crate::local_memory::save_preferences(
                    &app,
                    thread,
                    preferences,
                )?))
            }
        }
        ("GET", ["runtime", "memories"]) => Ok(reply(
            json!({"memories":crate::integrations::memories(&app,query.get("workspace_id").map(String::as_str).unwrap_or("default"),query.get("query").map(String::as_str).unwrap_or(""))?}),
        )),
        ("POST", ["runtime", "memories"]) => {
            let content = body["content"].as_str().unwrap_or("");
            ensure!(
                !content.trim().is_empty()
                    && content.len() <= 12000
                    && body["reference"].as_str().is_some_and(|s| !s.is_empty()),
                "记忆需要内容与来源"
            );
            let id = crate::types::id("memory");
            app.store.put("memory",&id,json!({"id":id,"workspace_id":body["workspace_id"].as_str().unwrap_or("default"),"content":content,"source":{"kind":"user","reference":body["reference"]},"expires_at":(chrono::Utc::now()+chrono::Duration::days(body["days"].as_i64().unwrap_or(30).clamp(1,365))).to_rfc3339()}))?;
            Ok(reply(json!({"id":id})))
        }
        ("DELETE", ["runtime", "memories", id]) => {
            let m = app
                .store
                .entity("memory", id)?
                .ok_or_else(|| anyhow::anyhow!("记忆不存在"))?;
            ensure!(
                m["workspace_id"].as_str()
                    == Some(
                        query
                            .get("workspace_id")
                            .map(String::as_str)
                            .unwrap_or("default")
                    ),
                "记忆不属于当前项目"
            );
            app.store.delete("memory", id)?;
            Ok(reply(json!({"deleted":true})))
        }
        ("GET", ["scheduled-tasks"]) => Ok(reply(json!({"tasks":app.store.entities("schedule")?}))),
        ("POST", ["scheduled-tasks"]) => Ok(reply(
            json!({"task":crate::schedules::save(&app,None,&body,None).await?}),
        )),
        ("PATCH", ["scheduled-tasks", id]) => Ok(reply(
            json!({"task":crate::schedules::save(&app,Some(id),&body,None).await?}),
        )),
        ("DELETE", ["scheduled-tasks", id]) => {
            crate::schedules::remove(&app, id, None).await?;
            Ok(reply(json!({"deleted":true})))
        }
        ("POST", ["scheduled-tasks", id, "cancel"]) => Ok(reply(
            json!({"task":crate::schedules::cancel(&app,id).await?}),
        )),
        ("GET", ["schedule-notices"]) => Ok(reply(
            json!({"notices":app.store.entities("schedule_notice")?}),
        )),
        ("POST", ["schedule-notices", id, "read"]) => Ok(reply(
            json!({"notice":crate::schedules::acknowledge(&app,id).await?}),
        )),
        (_, ["integrations", ..]) => integration_api(app, &method, &parts[1..], &query, body).await,
        (_, ["runtime", "worktrees", ..]) => worktree_api(app, &method, &parts[2..], body).await,
        _ => anyhow::bail!("接口不存在：{method} {path}"),
    }
}

pub fn stream(app: Arc<Workbench>, rid: &str, after: i64) -> Response {
    let rid = rid.to_string();
    let stream = futures::stream::unfold(
        (app, rid, after, false),
        |(app, rid, mut after, done)| async move {
            if done {
                return None;
            }
            let mut ticks = 0;
            loop {
                let notified = app.runtime.changed.notified();
                let events = app.store.events(&rid, after).unwrap_or_default();
                if !events.is_empty() {
                    let terminal = events.iter().any(|e| e["kind"] == "run_complete");
                    after = events
                        .last()
                        .and_then(|e| e["seq"].as_i64())
                        .unwrap_or(after);
                    let lines = events.iter().map(|e| format!("{e}\n")).collect::<String>();
                    drop(notified);
                    return Some((
                        Ok::<Bytes, std::io::Error>(Bytes::from(lines)),
                        (app, rid, after, terminal),
                    ));
                }
                if app
                    .store
                    .run(&rid)
                    .ok()
                    .is_some_and(|r| !matches!(r["status"].as_str(), Some("running" | "waiting")))
                {
                    return None;
                }
                tokio::select! {_=notified=>{},_=tokio::time::sleep(std::time::Duration::from_millis(250))=>{ticks+=1;}}
                if ticks >= 40 {
                    return Some((
                        Ok::<Bytes, std::io::Error>(Bytes::from(
                            "{\"kind\":\"stream_heartbeat\"}\n",
                        )),
                        (app, rid, after, false),
                    ));
                }
            }
        },
    );
    (
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(stream),
    )
        .into_response()
}

async fn integration_api(
    app: Arc<Workbench>,
    method: &str,
    parts: &[&str],
    query: &HashMap<String, String>,
    body: Value,
) -> Result<Response> {
    let workspace = query
        .get("workspace_id")
        .or(query.get("context_workspace_id"))
        .map(String::as_str)
        .unwrap_or("default");
    match (method, parts) {
        (_, ["skillhub", rest @ ..]) => Ok(reply(
            crate::skillhub::handle(&app, method, rest, query, body).await?,
        )),
        (_, ["package-sources", rest @ ..]) => {
            ensure!(
                !query.contains_key("workspace_id"),
                "插件来源请在全局范围管理"
            );
            let body = if method == "GET" {
                serde_json::to_value(query)?
            } else {
                body
            };
            Ok(reply(
                crate::plugin_sources::handle(app, method, rest, body).await?,
            ))
        }
        #[cfg(feature = "app-server")]
        ("POST", ["reconcile"]) => Ok(reply(
            crate::runtime::app_server::native_plugins::reconcile(&app).await?,
        )),
        ("GET", ["operations"]) => {
            let mut operations = app.store.entities("integration_operation")?;
            #[cfg(feature = "app-server")]
            {
                operations = operations
                    .iter()
                    .map(crate::runtime::app_server::native_plugins::public_operation)
                    .collect();
            }
            for operation in &mut operations {
                if let Some(object) = operation.as_object_mut() {
                    object.remove("desired_snapshot");
                    object.remove("previous_snapshot");
                }
            }
            Ok(reply(json!({"operations":operations})))
        }
        #[cfg(feature = "app-server")]
        (
            "POST",
            [
                "operations",
                id,
                action @ ("inspect" | "resolve" | "repair"),
            ],
        ) => Ok(reply(
            crate::runtime::app_server::native_plugins::recover_operation(app, id, action, body)
                .await?,
        )),
        ("GET", ["connectors"]) => Ok(reply(
            json!({"connectors":app.store.entities("connector")?.into_iter().map(crate::integrations::public_connector).collect::<Vec<_>>()}),
        )),
        ("GET", ["hooks"]) => Ok(reply(
            json!({"hooks":crate::plugin_hooks::snapshot(&app,query.get("workspace_id").map(String::as_str).unwrap_or("default"))?}),
        )),
        ("PUT", ["plugins", id, "hooks"]) => Ok(reply(
            crate::plugin_hooks::configure(
                &app,
                body["project_id"].as_str().unwrap_or("default"),
                id,
                &body,
            )
            .await?,
        )),
        ("GET", ["plugins"]) => Ok(reply(
            json!({"installed":crate::integrations::active_plugins(&app,query.get("workspace_id").map(String::as_str).unwrap_or("__global__"))?,"catalog":serde_json::from_str::<Value>(include_str!("plugin_catalog.json"))?,"errors":[]}),
        )),
        ("POST", ["plugins", "mcp"]) => {
            ensure!(!query.contains_key("workspace_id"), "请在全局范围添加插件");
            ensure!(
                body["name"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty() && s.len() <= 200),
                "插件名称无效"
            );
            let id = crate::types::id("plugin");
            let cid = if let Some(id) = body["connector_id"].as_str() {
                ensure!(app.store.entity("connector", id)?.is_some(), "连接不存在");
                id.to_string()
            } else {
                let cid = crate::types::id("connector");
                let connector = crate::integrations::configure_connection(
                    &app,
                    json!({"id":cid,"name":body["name"],"tools":[],"error":""}),
                    &body,
                )?;
                app.store.put("connector", &cid, connector)?;
                cid
            };
            let plugin = json!({"id":id,"name":body["name"],"description":"MCP 工具插件","version":"1.0.0","kind":"tools","connector":true,"connector_id":cid,"global_enabled":true,"skills":[],"overrides":{}});
            #[cfg(feature = "app-server")]
            {
                crate::runtime::app_server::native_plugins::transition_owned(
                    app.clone(),
                    "install".into(),
                    plugin,
                    Some(Value::Null),
                )
                .await?;
            }
            #[cfg(not(feature = "app-server"))]
            app.store.put("plugin", &id, plugin)?;
            if app
                .store
                .entity("connector", &cid)?
                .is_some_and(|c| c["auth_mode"] == "oauth")
            {
                return Ok(reply(
                    json!({"id":id,"connection":crate::integrations::public_connector(app.store.entity("connector",&cid)?.unwrap_or(Value::Null))}),
                ));
            }
            let connection = crate::integrations::connect(&app, &cid).await?;
            Ok(reply(json!({"id":id,"connection":connection})))
        }
        ("POST", ["plugins"]) => {
            let gate = app.configuration_gate.acquire().await?;
            ensure!(!query.contains_key("workspace_id"), "请在全局范围安装插件");
            let item = if let Some(package) = body.get("package") {
                crate::plugins::prepare_package(package, &app.data)?
            } else {
                let manifest = if let Some(id) = body["catalog_id"].as_str() {
                    serde_json::from_str::<Vec<Value>>(include_str!("plugin_catalog.json"))?
                        .into_iter()
                        .find(|p| p["id"] == id)
                        .ok_or_else(|| anyhow::anyhow!("目录插件不存在"))?
                } else {
                    body.get("manifest")
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("请提供声明式 manifest"))?
                };
                crate::plugins::prepare_manifest(manifest, &app.data)?
            };
            let id = item["id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("插件缺少 id"))?
                .to_string();
            ensure!(app.store.entity("plugin", &id)?.is_none(), "插件已安装");
            ensure!(
                !app.store
                    .entities("package_source_operation")?
                    .iter()
                    .any(|operation| operation["plugin_id"] == id
                        && matches!(operation["status"].as_str(), Some("executing" | "unknown"))),
                "插件来源操作未确认，请先核对回执，不能通过重新导入覆盖"
            );
            #[cfg(feature = "app-server")]
            {
                drop(gate);
                crate::runtime::app_server::native_plugins::transition_owned(
                    app.clone(),
                    "install".into(),
                    item,
                    Some(Value::Null),
                )
                .await?;
            }
            #[cfg(not(feature = "app-server"))]
            {
                app.store.put("plugin", &id, item)?;
                drop(gate);
            }
            Ok(reply(json!({"id":id})))
        }
        ("PATCH", ["plugins", id]) => {
            let gate = app.configuration_gate.acquire().await?;
            let previous = app
                .store
                .entity("plugin", id)?
                .ok_or_else(|| anyhow::anyhow!("插件不存在"))?;
            ensure!(
                app.store
                    .entity("integration_lock", &format!("plugin:{id}"))?
                    .is_none_or(|lock| lock["status"] == "completed"),
                "插件操作结果未确认，请先核对操作回执"
            );
            ensure!(
                !app.store
                    .entities("package_source_operation")?
                    .iter()
                    .any(|operation| operation["plugin_id"] == *id
                        && matches!(operation["status"].as_str(), Some("executing" | "unknown"))),
                "插件来源操作未确认，请先核对来源与官方操作回执"
            );
            let mut p = previous.clone();
            if let Some(cid) = body["connector_id"].as_str() {
                ensure!(
                    !query.contains_key("workspace_id"),
                    "服务配置请在全局范围修改"
                );
                ensure!(app.store.entity("connector", cid)?.is_some(), "连接不存在");
                p["connector_id"] = json!(cid);
            }
            if let Some(scope) = query.get("workspace_id") {
                if p["overrides"].is_null() {
                    p["overrides"] = json!({});
                }
                if body["enabled"].is_null() {
                    p["overrides"]
                        .as_object_mut()
                        .ok_or_else(|| anyhow::anyhow!("插件覆盖配置无效"))?
                        .remove(scope);
                } else {
                    p["overrides"][scope] = body["enabled"].clone();
                }
            } else {
                p["global_enabled"] = body["enabled"].clone();
            }
            p["revision"] = json!(crate::types::id("revision"));
            #[cfg(feature = "app-server")]
            if !query.contains_key("workspace_id") && body.get("enabled").is_some() {
                drop(gate);
                crate::runtime::app_server::native_plugins::transition_owned(
                    app.clone(),
                    "configure".into(),
                    p,
                    Some(previous),
                )
                .await?;
                return Ok(reply(json!({"saved":true})));
            }
            app.store.put("plugin", id, p)?;
            drop(gate);
            Ok(reply(json!({"saved":true})))
        }
        ("DELETE", ["plugins", id]) => {
            let gate = app.configuration_gate.acquire().await?;
            ensure!(
                app.store
                    .entity("integration_lock", &format!("plugin:{id}"))?
                    .is_none_or(|lock| lock["status"] == "completed"),
                "插件操作未确认，请先核对操作回执"
            );
            ensure!(
                !app.store
                    .entities("package_source_operation")?
                    .iter()
                    .any(|operation| operation["plugin_id"] == *id
                        && matches!(operation["status"].as_str(), Some("executing" | "unknown"))),
                "插件来源操作未确认，请先核对回执"
            );
            #[cfg(feature = "app-server")]
            if let Some(item) = app.store.entity("plugin", id)?
                && !item["native"].is_null()
            {
                let previous = item.clone();
                drop(gate);
                crate::runtime::app_server::native_plugins::transition_owned(
                    app.clone(),
                    "uninstall".into(),
                    item,
                    Some(previous),
                )
                .await?;
                return Ok(reply(json!({"deleted":true})));
            }
            ensure!(app.store.delete("plugin", id)?, "插件不存在");
            drop(gate);
            Ok(reply(json!({"deleted":true})))
        }
        ("GET", ["skills"]) => {
            let mut catalog = crate::integrations::skill_catalog(&app, workspace).await?;
            let listed = &mut catalog.skills;
            if !query.contains_key("workspace_id") {
                listed.retain(|s| s["source"] == "local" || s["scope"] == "project");
                listed.extend(
                    crate::integrations::skills(&app, "__global__")
                        .await?
                        .into_iter()
                        .filter(|s| s["source"] != "local" && s["scope"] != "project"),
                );
            }
            let skills = catalog
                .skills
                .into_iter()
                .map(|mut v| {
                    v.as_object_mut().map(|m| m.remove("content"));
                    v
                })
                .collect::<Vec<_>>();
            Ok(reply(json!({"skills":skills,"errors":catalog.errors})))
        }
        ("POST", ["skills"]) => {
            ensure!(!query.contains_key("workspace_id"), "请在全局范围导入技能");
            let content = body["content"].as_str().unwrap_or("");
            ensure!(
                !content.trim().is_empty() && content.len() <= 240000,
                "技能正文为空或过大"
            );
            let (name, description) = crate::skills::metadata(content, "imported")?;
            let id = crate::types::id("skill");
            app.store.put("skill",&id,json!({"id":id,"name":name,"description":description,"content":content,"source":"imported","scope":"global","removable":true}))?;
            Ok(reply(json!({"id":id})))
        }
        ("GET", ["skills", id]) => {
            let skill = crate::integrations::skills(&app, workspace)
                .await?
                .into_iter()
                .find(|s| s["id"] == *id)
                .ok_or_else(|| anyhow::anyhow!("技能不存在"))?;
            let package = if skill["source"] == "skillhub" {
                crate::skillhub::resource(&app, &skill, None)?
            } else {
                Value::Null
            };
            Ok(reply(
                json!({"content":skill["content"],"resources":package["resources"],"version":skill["version"],"coordinate":skill["coordinate"]}),
            ))
        }
        ("PATCH", ["skills", id]) => {
            let scope = query
                .get("workspace_id")
                .map(String::as_str)
                .unwrap_or("global");
            let key = format!("{scope}:{id}");
            if body["enabled"].is_null() {
                app.store.delete("skill_state", &key)?;
            } else {
                app.store
                    .put("skill_state", &key, body["enabled"].clone())?;
            }
            Ok(reply(json!({"saved":true})))
        }
        ("DELETE", ["skills", id]) => {
            let _gate = app.configuration_gate.acquire().await?;
            ensure!(
                app.store.entity("skill", id)?.is_some(),
                "只能移除独立导入的技能"
            );
            app.store.delete("skill", id)?;
            Ok(reply(json!({"deleted":true})))
        }
        ("POST", ["plugins", id, "connections"]) | ("DELETE", ["plugins", id, "connections"]) => {
            ensure!(
                !query.contains_key("workspace_id"),
                "服务配置请在全局范围修改"
            );
            let _gate = app.configuration_gate.acquire().await?;
            ensure!(body["reviewed"] == true, "请审核要关联或移除的服务配置");
            ensure!(
                app.store
                    .entity("integration_lock", &format!("plugin:{id}"))?
                    .is_none_or(|r| r["status"] == "completed"),
                "插件存在未确认操作"
            );
            ensure!(
                !app.store
                    .entities("package_source_operation")?
                    .iter()
                    .any(|r| r["plugin_id"] == *id
                        && matches!(r["status"].as_str(), Some("executing" | "unknown"))),
                "插件来源存在未确认操作"
            );
            let mut plugin = app
                .store
                .entity("plugin", id)?
                .ok_or_else(|| anyhow::anyhow!("插件不存在"))?;
            let mut ids = crate::integrations::connector_ids(&plugin);
            let cid = body["connector_id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| crate::types::id("connector"));
            let mut changes = Vec::new();
            if method == "DELETE" {
                ensure!(ids.contains(&cid), "服务不属于此插件");
                ids.retain(|id| id != &cid);
            } else {
                ensure!(
                    !ids.contains(&cid) && ids.len() < 16,
                    "服务已关联或超过16项"
                );
                if body["connector_id"].is_string() {
                    ensure!(
                        app.store.entity("connector", &cid)?.is_some(),
                        "服务配置不存在"
                    );
                } else {
                    let c = crate::integrations::configure_connection(
                        &app,
                        json!({"id":cid,"name":body["name"].as_str().unwrap_or(plugin["name"].as_str().unwrap_or("MCP")),"tools":[],"error":""}),
                        &body,
                    )?;
                    changes.push(("connector".into(), cid.clone(), c));
                }
                ids.push(cid.clone());
            }
            plugin["connector_ids"] = json!(ids);
            plugin["connector_id"] = ids.first().map(|s| json!(s)).unwrap_or(Value::Null);
            plugin["connector"] = json!(!ids.is_empty());
            plugin["revision"] = json!(crate::types::id("revision"));
            changes.push(("plugin".into(), (*id).into(), plugin));
            app.store.put_entities(&changes)?;
            Ok(reply(json!({"saved":true,"connector_id":cid})))
        }
        (_, ["plugins", id, "connections", cid, rest @ ..]) => {
            ensure!(
                !query.contains_key("workspace_id"),
                "服务配置请在全局范围修改"
            );
            let plugin = app
                .store
                .entity("plugin", id)?
                .ok_or_else(|| anyhow::anyhow!("插件不存在"))?;
            ensure!(
                crate::integrations::connector_ids(&plugin)
                    .iter()
                    .any(|id| id == cid),
                "服务不属于此插件"
            );
            connector_api(&app, method, cid, rest, body).await
        }
        (_, ["plugins", id, "connection", ..]) => {
            ensure!(
                !query.contains_key("workspace_id"),
                "服务配置请在全局范围修改"
            );
            let mut plugin = app
                .store
                .entity("plugin", id)?
                .ok_or_else(|| anyhow::anyhow!("插件不存在"))?;
            let cid = if let Some(cid) = plugin["connector_id"].as_str() {
                cid.to_string()
            } else {
                ensure!(
                    method == "PUT" && parts.len() == 3 && plugin["connector"] == true,
                    "插件没有连接"
                );
                let cid = crate::types::id("connector");
                let connector = crate::integrations::configure_connection(
                    &app,
                    json!({"id":cid,"name":plugin["name"],"tools":[],"error":""}),
                    &body,
                )?;
                app.store.put("connector", &cid, connector)?;
                plugin["connector_id"] = json!(cid);
                plugin["revision"] = json!(crate::types::id("revision"));
                app.store.put("plugin", id, plugin)?;
                cid
            };
            connector_api(&app, method, &cid, &parts[3..], body).await
        }
        (_, ["connectors", id, ..]) => {
            ensure!(
                !query.contains_key("workspace_id"),
                "服务配置请在全局范围修改"
            );
            connector_api(&app, method, id, &parts[2..], body).await
        }
        _ => anyhow::bail!("插件接口不存在"),
    }
}
async fn connector_api(
    app: &Workbench,
    method: &str,
    id: &str,
    parts: &[&str],
    body: Value,
) -> Result<Response> {
    let mut c = app
        .store
        .entity("connector", id)?
        .ok_or_else(|| anyhow::anyhow!("连接不存在"))?;
    match (method, parts) {
        ("GET", ["launch"]) => Ok(reply(
            app.store
                .entity("connector_launch", id)?
                .unwrap_or(json!({"status":"none"})),
        )),
        ("POST", ["launch", "resolve"]) => {
            Ok(reply(crate::mcp::resolve_launch(app, id, &body).await?))
        }
        #[cfg(feature = "app-server")]
        ("POST", ["oauth", "start"]) => Ok(reply(
            crate::runtime::app_server::connector_auth::start(app, id).await?,
        )),
        #[cfg(feature = "app-server")]
        ("POST", ["oauth", "callback"]) => Ok(reply(
            crate::runtime::app_server::connector_auth::callback(app, id, &body).await?,
        )),
        #[cfg(feature = "app-server")]
        ("POST", ["oauth", "clear"]) => Ok(reply(
            crate::runtime::app_server::connector_auth::logout(app, id).await?,
        )),
        #[cfg(feature = "app-server")]
        ("GET", ["oauth"]) => Ok(reply(crate::runtime::app_server::connector_auth::status(
            app, id,
        )?)),
        ("PUT", []) | ("PATCH", []) => {
            let _gate = app.configuration_gate.acquire().await?;
            let previous = c.clone();
            c = crate::integrations::configure_connection(app, c, &body)?;
            let mut changes = vec![("connector".into(), id.into(), c.clone())];
            if (c["url"] != previous["url"]
                || c["auth_mode"] != previous["auth_mode"]
                || c["transport"] != previous["transport"])
                && let Some(mut operation) = app.store.entity("connector_oauth", id)?
            {
                let active = matches!(operation["status"].as_str(), Some("waiting" | "starting"));
                operation["status"] = json!(if active { "clearing" } else { "cleared" });
                operation["configuration_changed"] = json!(true);
                if !active {
                    operation["stage"] = json!("stopped");
                }
                if let Some(key) = operation["operation_id"].as_str() {
                    changes.push((
                        "integration_operation".into(),
                        key.into(),
                        operation.clone(),
                    ));
                }
                changes.push(("connector_oauth".into(), id.into(), operation));
            }
            app.store.put_entities(&changes)?;
            Ok(reply(crate::integrations::public_connector(c)))
        }
        ("POST", ["test"]) => Ok(reply(crate::integrations::connect(app, id).await?)),
        ("POST", ["disconnect"]) => {
            c["connected"] = json!(false);
            c["revision"] = json!(crate::types::id("revision"));
            app.store.put("connector", id, c)?;
            Ok(reply(json!({"disconnected":true})))
        }
        ("PATCH", ["tools", _]) | ("PUT", ["tools"]) => {
            let tool = parts
                .get(1)
                .copied()
                .or(body["name"].as_str())
                .ok_or_else(|| anyhow::anyhow!("缺少工具名称"))?;
            ensure!(
                matches!(
                    body["policy"].as_str(),
                    Some("read" | "approval" | "disabled")
                ),
                "策略无效"
            );
            let t = c["tools"]
                .as_array_mut()
                .and_then(|a| a.iter_mut().find(|t| t["name"] == tool))
                .ok_or_else(|| anyhow::anyhow!("工具不存在"))?;
            t["policy"] = body["policy"].clone();
            c["revision"] = json!(crate::types::id("revision"));
            app.store.put("connector", id, c)?;
            Ok(reply(json!({"saved":true})))
        }
        _ => anyhow::bail!("连接接口不存在"),
    }
}

async fn worktree_api(
    app: Arc<Workbench>,
    method: &str,
    parts: &[&str],
    body: Value,
) -> Result<Response> {
    Ok(reply(
        crate::worktrees::handle(app, method, parts, body).await?,
    ))
}

pub async fn schedule_tool(ctx: Arc<RunContext>, name: &str, mut args: Value) -> Result<Value> {
    match name {
        "list_scheduled_tasks" => Ok(
            json!({"tasks":ctx.app.store.entities("schedule")?.into_iter().filter(|t|t["workspace_binding"]["workspace_id"]==ctx.request.workspace_id).collect::<Vec<_>>()}),
        ),
        "delete_scheduled_task" => {
            crate::schedules::remove(&ctx.app, args["task_id"].as_str().unwrap_or(""), Some(&ctx))
                .await?;
            Ok(json!({"deleted":true}))
        }
        "update_scheduled_task" => {
            let id = args["task_id"].as_str().unwrap_or("").to_owned();
            args.as_object_mut().map(|o| o.remove("task_id"));
            crate::schedules::save(&ctx.app, Some(&id), &args, Some(&ctx)).await
        }
        _ => crate::schedules::save(&ctx.app, None, &args, Some(&ctx)).await,
    }
}
pub(crate) fn next_schedule(kind: &str, args: &Value, timezone: &str) -> Result<String> {
    if kind == "once" {
        let date = chrono::DateTime::parse_from_rfc3339(
            args["run_at"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("一次性任务需要带时区 run_at"))?,
        )?;
        ensure!(date > chrono::Utc::now(), "执行时间必须在未来");
        return Ok(date.with_timezone(&chrono::Utc).to_rfc3339());
    }
    ensure!(kind == "cron", "调度类型无效");
    let raw = args["cron"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少 cron"))?;
    let tz: chrono_tz::Tz = timezone.parse()?;
    Ok(unix_cron(raw)?
        .iter()
        .filter_map(|s| s.upcoming(tz).next())
        .min()
        .ok_or_else(|| anyhow::anyhow!("cron 没有下次执行时间"))?
        .with_timezone(&chrono::Utc)
        .to_rfc3339())
}
fn unix_cron(raw: &str) -> Result<Vec<cron::Schedule>> {
    let fields = raw.split_whitespace().collect::<Vec<_>>();
    ensure!(fields.len() == 5, "cron 必须为5字段");
    let names = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
    let ordinal = |s: &str| -> Result<u8> {
        if let Some(i) = names.iter().position(|n| n.eq_ignore_ascii_case(s)) {
            return Ok(i as u8);
        }
        let value = s.parse::<u8>()?;
        ensure!(value <= 7, "cron 星期范围为0至7");
        Ok(value)
    };
    let weekday = if fields[4] == "*" {
        "*".into()
    } else {
        let mut days = std::collections::BTreeSet::new();
        for part in fields[4].split(',') {
            let (range, step) = part
                .split_once('/')
                .map(|(r, s)| Ok::<_, anyhow::Error>((r, s.parse::<usize>()?)))
                .transpose()?
                .unwrap_or((part, 1));
            ensure!(step > 0 && step <= 7, "cron 星期步长无效");
            let (start, end) = if range == "*" {
                (0, 6)
            } else if let Some((a, b)) = range.split_once('-') {
                (ordinal(a)?, ordinal(b)?)
            } else {
                let start = ordinal(range)?;
                (
                    start,
                    if part.contains('/') {
                        6.max(start)
                    } else {
                        start
                    },
                )
            };
            let sequence = if start <= end {
                (start..=end).collect::<Vec<_>>()
            } else {
                (start..=6).chain(0..=end).collect()
            };
            for day in sequence.into_iter().step_by(step) {
                days.insert(day % 7);
            }
        }
        days.into_iter()
            .map(|d| names[d as usize])
            .collect::<Vec<_>>()
            .join(",")
    };
    let expression =
        |dom: &str, dow: &str| format!("0 {} {} {dom} {} {dow}", fields[0], fields[1], fields[3]);
    // Unix cron uses OR when both day fields are constrained; cron's native API uses AND.
    if fields[2] != "*" && fields[4] != "*" {
        Ok(vec![
            expression(fields[2], "*").parse()?,
            expression("*", &weekday).parse()?,
        ])
    } else {
        Ok(vec![expression(fields[2], &weekday).parse()?])
    }
}

pub async fn scheduler(app: Arc<Workbench>) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        if let Err(error) = crate::schedules::tick(&app).await {
            eprintln!("schedule pass failed: {error}");
        }
    }
}

#[cfg(test)]
mod schedule_tests {
    use super::*;
    #[test]
    fn unix_weekdays_and_day_field_or_semantics() -> Result<()> {
        let start = chrono::DateTime::parse_from_rfc3339("2026-10-10T00:00:00+08:00")?;
        let weekday = unix_cron("0 9 * * 1-5")?
            .iter()
            .filter_map(|s| s.after(&start).next())
            .min()
            .ok_or_else(|| anyhow::anyhow!("no date"))?;
        assert_eq!(weekday.format("%a").to_string(), "Mon");
        let sunday = unix_cron("0 9 * * 0")?
            .iter()
            .filter_map(|s| s.after(&start).next())
            .min()
            .ok_or_else(|| anyhow::anyhow!("no date"))?;
        assert_eq!(sunday.format("%a").to_string(), "Sun");
        let start = chrono::DateTime::parse_from_rfc3339("2026-08-31T10:00:00+08:00")?;
        let either = unix_cron("0 9 1 * MON")?
            .iter()
            .filter_map(|s| s.after(&start).next())
            .min()
            .ok_or_else(|| anyhow::anyhow!("no date"))?;
        assert_eq!(either.format("%F").to_string(), "2026-09-01");
        Ok(())
    }
}
