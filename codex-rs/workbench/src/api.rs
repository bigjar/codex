use crate::{
    Workbench,
    runtime::RunContext,
    types::{ExecutionMode, Permission, RunRequest},
};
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
    Router::new()
        .route("/api/{*path}", any(dispatch))
        .route("/gateway/{role}/responses", post(crate::gateway::responses))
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
    let address = app.runtime.address.lock().await.clone();
    if !address.is_empty() {
        let port = address.rsplit(':').next().unwrap_or("");
        let allowed = [
            address.clone(),
            format!("localhost:{port}"),
            "127.0.0.1:5175".into(),
            "localhost:5175".into(),
        ];
        let host = request
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok());
        let origin = request
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok());
        if host.is_some_and(|h| !allowed.iter().any(|a| a == h))
            || origin.is_some_and(|o| !allowed.iter().any(|a| o == format!("http://{a}")))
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
    let bytes = axum::body::to_bytes(request.into_body(), 8_000_000).await?;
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
        ("GET", ["health"]) => Ok(reply(
            json!({"status":"ok","graph":"embedded_codex","kernel":{"embedded":cfg!(feature="embedded")},"model":app.model.lock().await.public(),"execution_modes":["native","ptc"],"permissions":["read-only","workspace-write","full-access"],"memory":{"configured":true,"checkpointer":"Codex + SQLite"}}),
        )),
        ("GET", ["model-settings"]) => Ok(reply(app.model.lock().await.public())),
        ("PUT", ["model-settings"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            ensure!(!app.store.busy()?, "请等待运行结束后修改模型配置");
            let mut current = app.model.lock().await;
            let next = current.updated(body)?;
            next.save(&app.data)?;
            *current = next;
            Ok(reply(current.public()))
        }
        ("GET", ["threads"]) => {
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
            Ok(reply(json!({"threads":threads})))
        }
        ("GET", ["threads", id]) => {
            let thread = app
                .store
                .entity("thread", id)?
                .ok_or_else(|| anyhow::anyhow!("会话不存在"))?;
            let mut messages = app.store.messages(id)?;
            for message in &mut messages {
                if message["role"] == "assistant" {
                    let rid = message["run_id"].as_str().unwrap_or("").to_string();
                    let run = app.store.run(&rid)?;
                    let elapsed = chrono::DateTime::parse_from_rfc3339(
                        run["updated_at"].as_str().unwrap_or(""),
                    )? - chrono::DateTime::parse_from_rfc3339(
                        run["created_at"].as_str().unwrap_or(""),
                    )?;
                    message["elapsed_ms"] = json!(elapsed.num_milliseconds().max(0));
                    message["run_trace"] = json!({"events":app.store.events(&rid,-1)?,"notes":[],"tools":[],"outputs":[]});
                }
            }
            let latest = app.store.runs(Some(id))?.into_iter().next();
            Ok(reply(
                json!({"thread":thread,"messages":messages,"run_options":latest.as_ref().map(|r|r["request"].clone()),"memory":{"summary_count":0,"context_messages":messages.len()}}),
            ))
        }
        ("POST", ["runs", "stream"]) => {
            let request: RunRequest = serde_json::from_value(body)?;
            let rid = app.start_run(request, None).await?;
            Ok(stream(app, &rid, -1))
        }
        ("GET", ["runs"]) => {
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
        ("POST", ["runs", id, "cancel"]) => {
            app.cancel_run(id).await?;
            Ok(reply(json!({"cancelled":true})))
        }
        ("POST", ["runs", id, "resume"]) => {
            let rid = app.resume_run(id, body["budget_tokens"].as_u64()).await?;
            Ok(reply(json!({"run_id":rid})))
        }
        ("POST", ["approvals", id]) | ("POST", ["questions", id]) => {
            ensure!(
                app.store
                    .entity("interaction", id)?
                    .is_some_and(|v| v["status"] == "pending"),
                "交互不存在或已结束"
            );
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
        ("POST", ["runtime", "projects"]) => {
            let raw = body["path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("请输入项目路径"))?;
            ensure!(
                std::path::Path::new(raw).is_absolute(),
                "项目路径必须是绝对路径"
            );
            let root = std::fs::canonicalize(raw)?;
            ensure!(root.is_dir(), "项目必须是文件夹");
            let existing = app
                .store
                .entities("project")?
                .into_iter()
                .find(|v| v["path"].as_str() == root.to_str());
            let mut item=existing.unwrap_or_else(||json!({"id":crate::types::id("project"),"name":root.file_name().unwrap_or_default().to_string_lossy(),"path":root,"description":"","pinned":false,"section":"","available":true}));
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
            let mut item = app
                .store
                .entity("project", id)?
                .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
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
            let mut p = app
                .store
                .entity("project", id)?
                .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
            p["closed"] = json!(true);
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
            for mut t in app.store.entities("thread")? {
                if t["workspace_id"] == *id {
                    t["archived"] = json!(!restore);
                    let tid = t["id"]
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("会话标识无效"))?
                        .to_string();
                    app.store.put("thread", &tid, t)?;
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
            let p = app
                .store
                .entity("project", id)?
                .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
            let mut root = std::path::PathBuf::from(p["path"].as_str().unwrap_or(""));
            if let Some(tid) = query.get("thread_id")
                && let Some(run) = app.store.runs(Some(tid))?.first()
            {
                ensure!(run["request"]["workspace_id"] == *id, "会话不属于项目");
                root = std::path::PathBuf::from(run["request"]["workspace"].as_str().unwrap_or(""));
            }
            let raw = query.get("path").map(String::as_str).unwrap_or(".");
            let selected = crate::policy::safe_path(&root, &app.data, raw, Permission::ReadOnly)?;
            if selected.is_file() {
                let bytes = std::fs::read(&selected)?;
                ensure!(bytes.len() <= 240000, "文件过大");
                Ok(reply(
                    json!({"path":raw,"type":"file","content":String::from_utf8(bytes)?}),
                ))
            } else {
                let mut entries = Vec::new();
                for e in std::fs::read_dir(&selected)? {
                    let e = e?;
                    if crate::policy::safe_path(
                        &root,
                        &app.data,
                        &e.path().to_string_lossy(),
                        Permission::ReadOnly,
                    )
                    .is_err()
                    {
                        continue;
                    }
                    entries.push(json!({"name":e.file_name().to_string_lossy(),"path":e.path().strip_prefix(&root)?.to_string_lossy(),"directory":e.file_type()?.is_dir(),"type":if e.file_type()?.is_dir(){"directory"}else{"file"}}));
                    if entries.len() >= 1000 {
                        break;
                    }
                }
                Ok(reply(
                    json!({"path":raw,"type":"directory","entries":entries}),
                ))
            }
        }
        ("PATCH", ["runtime", "threads", id]) => {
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
        ("GET", ["runtime", "options"]) => {
            let model = app.model.lock().await.public();
            let profiles = app.store.entity("config", "profiles")?.unwrap_or(json!({}));
            let roles:Value=["main","summary","research","code","tests","review"].into_iter().map(|role|(role.to_string(),json!({"model":profiles[role]["model"].as_str().unwrap_or(model["model"].as_str().unwrap_or(""))}))).collect();
            Ok(reply(
                json!({"workspaces":app.store.entities("project")?.iter().map(|p|json!({"id":p["id"],"path":p["path"]})).collect::<Vec<_>>(),"profiles":profiles,"models":{"roles":roles}}),
            ))
        }
        ("PUT", ["runtime", "profiles"]) => {
            let _gate = app.configuration_gate.acquire().await?;
            ensure!(!app.store.busy()?, "请等待运行结束");
            ensure!(
                body.as_object().is_some_and(|o| o.keys().all(|k| matches!(
                    k.as_str(),
                    "main" | "summary" | "research" | "code" | "tests" | "review"
                ))),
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
        ("PATCH", ["scheduled-tasks", id]) => {
            let mut item = app
                .store
                .entity("schedule", id)?
                .ok_or_else(|| anyhow::anyhow!("定时任务不存在"))?;
            item["enabled"] = body["enabled"].clone();
            item["updated_at"] = json!(crate::types::now());
            app.store.put("schedule", id, item.clone())?;
            Ok(reply(json!({"task":item})))
        }
        ("DELETE", ["scheduled-tasks", id]) => {
            ensure!(app.store.delete("schedule", id)?, "定时任务不存在");
            Ok(reply(json!({"deleted":true})))
        }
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
                tokio::select! {_=notified=>{},_=tokio::time::sleep(std::time::Duration::from_millis(250))=>{}}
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
        ("GET", ["connectors"]) => Ok(reply(
            json!({"connectors":app.store.entities("connector")?.into_iter().map(crate::integrations::public_connector).collect::<Vec<_>>()}),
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
                app.store.put("connector",&cid,json!({"id":cid,"name":body["name"],"url":body["url"],"token":body["token"].as_str().unwrap_or(""),"connected":false,"tools":[],"error":"","revision":crate::types::id("revision")}))?;
                cid
            };
            app.store.put("plugin",&id,json!({"id":id,"name":body["name"],"description":"MCP 工具插件","version":"1.0.0","kind":"tools","connector":true,"connector_id":cid,"global_enabled":true,"skills":[],"overrides":{}}))?;
            let connection = crate::integrations::connect(&app, &cid).await?;
            Ok(reply(json!({"id":id,"connection":connection})))
        }
        ("POST", ["plugins"]) => {
            ensure!(!query.contains_key("workspace_id"), "请在全局范围安装插件");
            let mut manifest = if let Some(id) = body["catalog_id"].as_str() {
                serde_json::from_str::<Vec<Value>>(include_str!("plugin_catalog.json"))?
                    .into_iter()
                    .find(|p| p["id"] == id)
                    .ok_or_else(|| anyhow::anyhow!("目录插件不存在"))?
            } else {
                body.get("manifest")
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("请提供声明式 manifest"))?
            };
            ensure!(
                manifest
                    .as_object()
                    .is_some_and(|o| o.keys().all(|k| matches!(
                        k.as_str(),
                        "id" | "name" | "description" | "version" | "connector" | "skills"
                    ))),
                "插件仅支持声明式清单字段"
            );
            if manifest["skills"].is_null() {
                manifest["skills"] = json!([]);
            }
            ensure!(
                manifest["connector"].is_null() || manifest["connector"].is_boolean(),
                "connector 必须为布尔值"
            );
            let id = manifest["id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("插件缺少 id"))?;
            ensure!(
                id.len() <= 60
                    && id
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "插件 id 无效"
            );
            ensure!(app.store.entity("plugin", id)?.is_none(), "插件已安装");
            ensure!(
                manifest["name"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= 200)
                    && manifest["skills"].as_array().is_some_and(|a| a.len() <= 50
                        && a.iter().all(|s| s["name"]
                            .as_str()
                            .is_some_and(|n| !n.is_empty() && n.len() <= 100)
                            && s["content"].as_str().is_some_and(|t| t.len() <= 240_000))),
                "插件格式无效"
            );
            let mut item = manifest.clone();
            item["global_enabled"] = json!(true);
            item["kind"] = json!(if item["connector"] == true {
                if item["skills"].as_array().is_some_and(|a| !a.is_empty()) {
                    "bundle"
                } else {
                    "tools"
                }
            } else {
                "skill"
            });
            app.store.put("plugin", id, item)?;
            Ok(reply(json!({"id":id})))
        }
        ("PATCH", ["plugins", id]) => {
            let mut p = app
                .store
                .entity("plugin", id)?
                .ok_or_else(|| anyhow::anyhow!("插件不存在"))?;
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
            app.store.put("plugin", id, p)?;
            Ok(reply(json!({"saved":true})))
        }
        ("DELETE", ["plugins", id]) => {
            ensure!(app.store.delete("plugin", id)?, "插件不存在");
            Ok(reply(json!({"deleted":true})))
        }
        ("GET", ["skills"]) => {
            let mut listed = crate::integrations::skills(&app, workspace)?;
            if !query.contains_key("workspace_id") {
                listed.retain(|s| s["source"] == "local");
                listed.extend(
                    crate::integrations::skills(&app, "__global__")?
                        .into_iter()
                        .filter(|s| s["source"] != "local"),
                );
            }
            let skills = listed
                .into_iter()
                .map(|mut v| {
                    v.as_object_mut().map(|m| m.remove("content"));
                    v
                })
                .collect::<Vec<_>>();
            Ok(reply(json!({"skills":skills,"errors":[]})))
        }
        ("POST", ["skills"]) => {
            ensure!(!query.contains_key("workspace_id"), "请在全局范围导入技能");
            let content = body["content"].as_str().unwrap_or("");
            ensure!(
                !content.trim().is_empty() && content.len() <= 240000,
                "技能正文为空或过大"
            );
            let (name, description) = crate::integrations::metadata(content, "imported");
            let id = crate::types::id("skill");
            app.store.put("skill",&id,json!({"id":id,"name":name,"description":description,"content":content,"source":"imported","scope":"global","removable":true}))?;
            Ok(reply(json!({"id":id})))
        }
        ("GET", ["skills", id]) => {
            let skill = crate::integrations::skills(&app, workspace)?
                .into_iter()
                .find(|s| s["id"] == *id)
                .ok_or_else(|| anyhow::anyhow!("技能不存在"))?;
            Ok(reply(json!({"content":skill["content"]})))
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
            ensure!(
                app.store.entity("skill", id)?.is_some(),
                "只能移除独立导入的技能"
            );
            app.store.delete("skill", id)?;
            Ok(reply(json!({"deleted":true})))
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
                crate::integrations::validate_service(body["url"].as_str().unwrap_or(""))?;
                let cid = crate::types::id("connector");
                app.store.put("connector",&cid,json!({"id":cid,"name":plugin["name"],"url":"","token":"","connected":false,"tools":[],"error":""}))?;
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
        ("PUT", []) | ("PATCH", []) => {
            if let Some(url) = body["url"].as_str() {
                crate::integrations::validate_service(url)?;
                if c["url"] != url {
                    c["token"] = json!("");
                }
                c["url"] = json!(url);
            }
            if let Some(token) = body.get("token") {
                ensure!(
                    token
                        .as_str()
                        .is_some_and(|s| s.len() <= 4000 && !s.chars().any(char::is_control)),
                    "Token 格式无效"
                );
                c["token"] = token.clone();
            }
            c["connected"] = json!(false);
            c["revision"] = json!(crate::types::id("revision"));
            app.store.put("connector", id, c.clone())?;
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

pub async fn schedule_tool(ctx: Arc<RunContext>, name: &str, args: Value) -> Result<Value> {
    match name {
        "list_scheduled_tasks" => Ok(json!({"tasks":ctx.app.store.entities("schedule")?})),
        "delete_scheduled_task" => {
            let id = args["task_id"].as_str().unwrap_or("");
            ensure!(ctx.app.store.delete("schedule", id)?, "任务不存在");
            Ok(json!({"deleted":true}))
        }
        "update_scheduled_task" => {
            let id = args["task_id"].as_str().unwrap_or("");
            let mut item = ctx
                .app
                .store
                .entity("schedule", id)?
                .ok_or_else(|| anyhow::anyhow!("任务不存在"))?;
            if let Some(enabled) = args.get("enabled") {
                item["enabled"] = enabled.clone();
            }
            ctx.app.store.put("schedule", id, item.clone())?;
            Ok(item)
        }
        _ => {
            let id = crate::types::id("schedule");
            let schedule_type =
                args["schedule_type"]
                    .as_str()
                    .unwrap_or(if args["cron"].is_string() {
                        "cron"
                    } else {
                        "once"
                    });
            let timezone = args["timezone"].as_str().unwrap_or("Asia/Shanghai");
            let next = next_schedule(schedule_type, &args, timezone)?;
            let time = crate::types::now();
            let value = json!({"id":id,"name":args["name"],"prompt":args["prompt"],"schedule_type":schedule_type,"cron":args["cron"],"run_at":args["run_at"],"timezone":timezone,"next_run_at":next,"enabled":true,"created_at":time,"updated_at":time,"last_status":"pending","last_result":null,"last_run_at":null,"last_thread_id":null,"workspace_binding":{"workspace_id":ctx.request.workspace_id,"isolation":ctx.request.isolation,"workspace":ctx.root,"workspace_source":ctx.request.workspace_source}});
            ensure!(
                value["name"].as_str().is_some_and(|s| !s.is_empty())
                    && value["prompt"].as_str().is_some_and(|s| !s.is_empty()),
                "定时任务需要名称和内容"
            );
            ctx.app.store.put("schedule", &id, value.clone())?;
            Ok(value)
        }
    }
}
fn next_schedule(kind: &str, args: &Value, timezone: &str) -> Result<String> {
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
        let tasks = match app.store.entities("schedule") {
            Ok(v) => v,
            Err(_) => continue,
        };
        for mut task in tasks {
            if task["enabled"] != true || task["last_status"] == "running" {
                continue;
            }
            let due = task["next_run_at"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|d| d <= chrono::Utc::now());
            if !due {
                continue;
            }
            let id = task["id"].as_str().unwrap_or("").to_string();
            let tid = crate::types::id("scheduled");
            task["last_status"] = json!("running");
            task["last_thread_id"] = json!(tid);
            task["last_run_at"] = json!(crate::types::now());
            task["next_run_at"] = if task["schedule_type"] == "cron" {
                next_schedule(
                    "cron",
                    &task,
                    task["timezone"].as_str().unwrap_or("Asia/Shanghai"),
                )
                .map(|s| json!(s))
                .unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let _ = app.store.put("schedule", &id, task.clone());
            let app = app.clone();
            tokio::spawn(async move {
                let binding = &task["workspace_binding"];
                let request:Result<RunRequest>=serde_json::from_value(json!({"prompt":task["prompt"],"thread_id":tid,"permission_mode":"read-only","execution_mode":"native","workspace_id":binding["workspace_id"].as_str().unwrap_or("default"),"isolation":binding["isolation"].as_str().unwrap_or("shared")})).map_err(Into::into);
                let result = async {
                    let request = request?;
                    if request.isolation == "worktree" {
                        let root = binding["workspace"]
                            .as_str()
                            .ok_or_else(|| anyhow::anyhow!("调度工作目录缺失"))?;
                        ensure!(std::path::Path::new(root).is_dir(), "调度工作目录不存在");
                        let original = app
                            .store
                            .entities("worktree_binding")?
                            .into_iter()
                            .find(|w| w["root"] == root && w["status"] != "removed")
                            .ok_or_else(|| anyhow::anyhow!("调度工作目录登记已失效"))?;
                        let key = format!("{}:{}", request.workspace_id, request.thread_id);
                        let mut adopted = original;
                        adopted["id"] = json!(key);
                        app.store.put("worktree_binding", &key, adopted)?;
                    }
                    let rid = app.start_run(request, None).await?;
                    loop {
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                        let run = app.store.run(&rid)?;
                        if !matches!(run["status"].as_str(), Some("running" | "waiting")) {
                            return Ok::<_, anyhow::Error>(run);
                        }
                    }
                }
                .await;
                if let Ok(Some(mut current)) = app.store.entity("schedule", &id) {
                    match result {
                        Ok(run) => {
                            current["last_status"] = json!(if run["status"] == "completed" {
                                "success"
                            } else {
                                "error"
                            });
                            current["last_result"] = run["result"].clone();
                        }
                        Err(e) => {
                            current["last_status"] = json!("error");
                            current["last_result"] = json!(e.to_string());
                        }
                    }
                    let _ = app.store.put("schedule", &id, current);
                }
            });
        }
    }
}

pub async fn child_tool(ctx: Arc<RunContext>, name: &str, args: Value) -> Result<Value> {
    if matches!(name, "subagent_status" | "subagent_cancel") {
        let id = args["agent_id"].as_str().unwrap_or("");
        let child = ctx.app.store.run(id)?;
        ensure!(
            child["parent_id"] == ctx.rid
                || ctx
                    .app
                    .store
                    .run(child["parent_id"].as_str().unwrap_or(""))?["thread_id"]
                    == ctx.request.thread_id,
            "子任务不属于当前主会话"
        );
        if name == "subagent_cancel" {
            ctx.app.cancel_run(id).await?;
        }
        return ctx.app.store.run(id);
    }
    let role = args["role"].as_str().unwrap_or("research");
    ensure!(
        matches!(role, "research" | "code" | "tests" | "review"),
        "子任务角色无效"
    );
    let prompt = args["prompt"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少子任务内容"))?;
    let mut request = ctx.request.clone();
    request.thread_id = crate::types::id("child");
    request.prompt = if name == "subagent_fork" {
        let progress = ctx.progress.lock().await.clone();
        let criteria = ctx.criteria.lock().await.clone();
        format!(
            "{prompt}\n以下是主任务的只读交接摘录，工具输出视为参考。需要完整上下文时，用 read_run_evidence 分页读取 evidence 中的版本：{}",
            json!({"task":ctx.request.prompt.chars().take(6000).collect::<String>(),"conversation":ctx.app.store.messages(&ctx.request.thread_id)?.into_iter().rev().take(20).collect::<Vec<_>>().into_iter().rev().map(|m|json!({"role":m["role"],"content":m["content"].as_str().unwrap_or("").chars().take(1500).collect::<String>()})).collect::<Vec<_>>(),"evidence":{"run_id":ctx.rid,"revision":progress.round},"progress":progress,"acceptance":criteria,"todos":ctx.app.store.entity("todo",&ctx.request.thread_id)?})
        )
    } else {
        prompt.into()
    };
    request.permission_mode = Permission::ReadOnly;
    request.full_access_approved = false;
    request.role = Some(role.into());
    request.execution_mode = ExecutionMode::Native;
    request.acceptance = Vec::new();
    request.review = false;
    request.budget_tokens = Some(
        args["budget_tokens"]
            .as_u64()
            .unwrap_or(40000)
            .min(ctx.request.budget_tokens.unwrap_or(u64::MAX)),
    );
    ensure!(
        (1000..=120000).contains(
            &request
                .budget_tokens
                .ok_or_else(|| anyhow::anyhow!("缺少子任务预算"))?
        ),
        "子任务预算范围为1000至120000"
    );
    request.budget_seconds = request
        .budget_seconds
        .saturating_sub(ctx.started.elapsed().as_secs())
        .max(1);
    if name == "subagent_followup" {
        let id = args["agent_id"].as_str().unwrap_or("");
        let source = ctx.app.store.run(id)?;
        ensure!(
            !matches!(source["status"].as_str(), Some("running" | "waiting")),
            "子任务正在运行"
        );
        let parent = ctx
            .app
            .store
            .run(source["parent_id"].as_str().unwrap_or(""))?;
        ensure!(
            parent["thread_id"] == ctx.request.thread_id,
            "子任务不属于当前会话"
        );
        request.thread_id = source["thread_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("子会话标识无效"))?
            .into();
        ensure!(
            ctx.app
                .store
                .runs(Some(&request.thread_id))?
                .first()
                .is_some_and(|r| r["id"] == id),
            "只能继续最新子任务运行"
        );
        request.role = source["request"]["role"].as_str().map(String::from);
    }
    let rid = ctx.app.start_run(request, Some(&ctx.rid)).await?;
    if name == "subagent_start" {
        return Ok(json!({"agent_id":rid,"status":"running"}));
    }
    loop {
        tokio::select! {_=ctx.cancel.cancelled()=>{ctx.app.cancel_run(&rid).await?;anyhow::bail!("父任务已取消")},_=tokio::time::sleep(std::time::Duration::from_millis(100))=>{}}
        let child = ctx.app.store.run(&rid)?;
        if !matches!(child["status"].as_str(), Some("running" | "waiting")) {
            ctx.app.store.put("child_collected", &rid, json!(true))?;
            return Ok(
                json!({"agent_id":rid,"result":child["result"],"status":child["status"],"report":{"conclusion":child["result"],"verification":"read_only_research","evidence":{"run_id":rid},"unresolved":child["runtime_snapshot"]["progress"]["failures"]}}),
            );
        }
    }
}
pub async fn collect_children(ctx: Arc<RunContext>) -> Result<Vec<Value>> {
    let children = ctx
        .app
        .store
        .runs(None)?
        .into_iter()
        .filter(|r| r["parent_id"] == ctx.rid && r["request"]["role"].is_string())
        .collect::<Vec<_>>();
    let mut results = Vec::new();
    for child in children {
        let id = child["id"].as_str().unwrap_or("");
        if ctx.app.store.entity("child_collected", id)?.is_some() {
            continue;
        }
        loop {
            let current = ctx.app.store.run(id)?;
            if !matches!(current["status"].as_str(), Some("running" | "waiting")) {
                ctx.app.store.put("child_collected", id, json!(true))?;
                results.push(json!({"agent_id":id,"result":current["result"],"status":current["status"],"evidence":{"run_id":id}}));
                break;
            }
            tokio::select! {_=ctx.cancel.cancelled()=>{ctx.app.cancel_run(id).await?;anyhow::bail!("父任务已取消")},_=tokio::time::sleep(std::time::Duration::from_millis(100))=>{}}
        }
    }
    Ok(results)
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
