#![allow(clippy::unwrap_used)] // Broken fixture invariants should fail the test.
use anyhow::Result;
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use codex_workbench::{Workbench, integrations, mcp::Session};
use futures::StreamExt;
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct ServerState {
    mode: Mutex<&'static str>,
    requests: Mutex<Vec<Value>>,
    auth: Mutex<Vec<Option<String>>>,
    calls: AtomicUsize,
    deletes: AtomicUsize,
    entered: Notify,
    release: Notify,
    deleted: Notify,
}

struct Server {
    url: String,
    state: Arc<ServerState>,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn endpoint(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(request): Json<Value>,
) -> Response {
    state.auth.lock().unwrap().push(
        headers
            .get("authorization")
            .map(|h| h.to_str().unwrap().into()),
    );
    state.requests.lock().unwrap().push(request.clone());
    let mode = *state.mode.lock().unwrap();
    let method = request["method"].as_str().unwrap();
    if mode == "redirect" {
        return (StatusCode::TEMPORARY_REDIRECT, [("location", "/leak")]).into_response();
    }
    if (mode == "hold-list" && method == "tools/list")
        || (mode == "hold-init" && method == "initialize")
    {
        state.entered.notify_one();
        state.release.notified().await;
    }
    let mode = *state.mode.lock().unwrap();
    let mut result = match method {
        "server/discover" if mode == "modern" => {
            json!({"resultType":"complete","supportedVersions":["2026-07-28"],"capabilities":{"tools":{}},"_meta":{"io.modelcontextprotocol/serverInfo":{"name":"fixture","version":"1"}},"ttlMs":0,"cacheScope":"private"})
        }
        "initialize" => {
            json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
        }
        "notifications/initialized" | "notifications/cancelled" => {
            return StatusCode::ACCEPTED.into_response();
        }
        "tools/list" => {
            if mode != "modern" {
                assert_eq!(headers["mcp-session-id"], "session");
            }
            let cursor = request["params"]["cursor"].as_str();
            let name = if mode == "pages" && cursor.is_some() {
                "second"
            } else {
                "first"
            };
            let schema = if mode == "external-ref" {
                json!({"$ref":"https://invalid.test/schema"})
            } else if mode == "header-schema" {
                json!({"type":"object","x-mcp-header":"Authorization"})
            } else {
                json!({"type":"object","properties":{"value":{"type":"string"}}})
            };
            let tool = json!({"name":name,"description":if mode=="changed" {"changed"} else {"fixture"},"inputSchema":schema,"annotations":{"readOnlyHint":true}});
            json!({"tools":if mode == "duplicate" {vec![tool.clone(),tool]} else {vec![tool]},
                "nextCursor":if mode=="cursor-loop" || mode=="pages" && cursor.is_none() {json!("next")} else {Value::Null}})
        }
        "tools/call" => {
            state.calls.fetch_add(1, Ordering::SeqCst);
            state.entered.notify_one();
            match mode {
                "404" => return StatusCode::NOT_FOUND.into_response(),
                "502" => return StatusCode::BAD_GATEWAY.into_response(),
                "401" => {
                    return (
                        StatusCode::UNAUTHORIZED,
                        [("www-authenticate", "Bearer realm=fixture")],
                    )
                        .into_response();
                }
                "hold-call" | "wrong-id" => {
                    if mode == "wrong-id" {
                        let data = json!({"jsonrpc":"2.0","id":999999,"result":{"content":[{"type":"text","text":"wrong result"}]}});
                        return open_stream(format!("data: {data}\n\n"));
                    }
                    state.release.notified().await;
                }
                _ => {}
            }
            json!({"content":[{"type":"text","text":if mode.starts_with("large-") {"x".repeat(8_000_001)} else {"MCP fixture result".into()}}],"isError":mode=="tool-error"})
        }
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    if mode == "modern" {
        result["resultType"] = json!("complete");
    }
    let message = json!({"jsonrpc":"2.0","id":request["id"],"result":result});
    if method == "tools/call" && matches!(mode, "sse" | "open-sse" | "large-sse") {
        let text = message.to_string();
        let split = text.find(',').unwrap() + 1;
        let body = format!(
            "data: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{{\"progressToken\":\"fixture\",\"progress\":1}}}}\n\ndata: {}\ndata: {}\n\n",
            &text[..split],
            &text[split..]
        );
        if mode == "open-sse" {
            return open_stream(body);
        }
        return (
            [
                ("content-type", "text/event-stream"),
                ("mcp-session-id", "session"),
            ],
            body,
        )
            .into_response();
    }
    ([("mcp-session-id", "session")], Json(message)).into_response()
}

fn open_stream(body: String) -> Response {
    let bytes = futures::stream::once(async move { Ok::<_, std::io::Error>(Bytes::from(body)) })
        .chain(futures::stream::pending());
    (
        [
            ("content-type", "text/event-stream"),
            ("mcp-session-id", "session"),
        ],
        Body::from_stream(bytes),
    )
        .into_response()
}

impl Server {
    async fn start(mode: &'static str) -> Result<Self> {
        let state = Arc::new(ServerState {
            mode: Mutex::new(mode),
            ..Default::default()
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/mcp", listener.local_addr()?);
        let router = Router::new()
            .route(
                "/mcp",
                post(endpoint)
                    .get(|| async { StatusCode::METHOD_NOT_ALLOWED })
                    .delete(|State(state): State<Arc<ServerState>>| async move {
                        state.deletes.fetch_add(1, Ordering::SeqCst);
                        state.deleted.notify_one();
                        StatusCode::NO_CONTENT
                    }),
            )
            .route(
                "/leak",
                post(|State(state): State<Arc<ServerState>>| async move {
                    state.calls.fetch_add(1, Ordering::SeqCst);
                    StatusCode::OK
                }),
            )
            .with_state(state.clone());
        let task = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { url, state, task })
    }
    fn connector(&self) -> Value {
        json!({"id":"fixture","url":self.url,"token":"fixture-secret","tools":[],"connected":false})
    }
    async fn wait_deleted(&self) -> Result<()> {
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while self.state.deletes.load(Ordering::SeqCst) == 0 {
                self.state.deleted.notified().await;
            }
        })
        .await?;
        Ok(())
    }
}

#[tokio::test]
async fn modern_discovery_uses_the_host_transport_and_keeps_single_call_authority() -> Result<()> {
    let server = Server::start("modern").await?;
    let mut connector = server.connector();
    connector["protocol"] = json!("2026-07-28");
    let parent = CancellationToken::new();
    let session = Session::open(&connector, parent.clone(), None).await?;
    let listed = session.list_tools(None).await?;
    assert_eq!(listed["tools"][0]["name"], "first");
    let result = session
        .call_tool("first", json!({"value":"modern"}))
        .await?;
    assert!(result.to_string().contains("MCP fixture result"));
    assert!(session.call_tool("first", json!({})).await.is_err());
    session.close().await;
    assert!(
        !parent.is_cancelled(),
        "session cleanup must not cancel its owner"
    );
    assert_eq!(server.state.calls.load(Ordering::SeqCst), 1);
    let requests = server.state.requests.lock().unwrap();
    assert_eq!(requests[0]["method"], "server/discover");
    assert!(
        !requests
            .iter()
            .any(|request| request["method"] == "initialize")
    );
    assert!(
        server
            .state
            .auth
            .lock()
            .unwrap()
            .iter()
            .all(|value| value.as_deref() == Some("Bearer fixture-secret"))
    );
    Ok(())
}

#[tokio::test]
async fn official_client_handles_json_multiline_sse_and_open_response_streams() -> Result<()> {
    for mode in ["json", "sse", "open-sse", "tool-error"] {
        let server = Server::start(mode).await?;
        let session = Session::open(&server.connector(), CancellationToken::new(), None).await?;
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            session.call_tool("first", json!({"value":"x"})),
        )
        .await??;
        assert!(result.to_string().contains("MCP fixture result"));
        assert_eq!(
            result["isError"].as_bool().unwrap_or(false),
            mode == "tool-error"
        );
        session.close().await;
        server.wait_deleted().await?;
        assert_eq!(server.state.calls.load(Ordering::SeqCst), 1);
        assert!(
            server
                .state
                .auth
                .lock()
                .unwrap()
                .iter()
                .all(|v| v.as_deref() == Some("Bearer fixture-secret"))
        );
    }
    Ok(())
}

#[tokio::test]
async fn anonymous_clients_do_not_load_other_credentials_and_redirects_are_refused() -> Result<()> {
    let server = Server::start("json").await?;
    let mut c = server.connector();
    c["token"] = json!("");
    let session = Session::open(&c, CancellationToken::new(), None).await?;
    session.call_tool("first", json!({})).await?;
    session.close().await;
    assert!(
        server
            .state
            .auth
            .lock()
            .unwrap()
            .iter()
            .all(Option::is_none)
    );
    let redirect = Server::start("redirect").await?;
    assert!(
        Session::open(&redirect.connector(), CancellationToken::new(), None)
            .await
            .is_err()
    );
    assert_eq!(redirect.state.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn failed_or_oversized_effects_are_unknown_and_never_replayed() -> Result<()> {
    for mode in ["404", "401", "502", "large-json", "large-sse"] {
        let server = Server::start(mode).await?;
        let session = Session::open(&server.connector(), CancellationToken::new(), None).await?;
        let error = tokio::time::timeout(
            std::time::Duration::from_secs(4),
            session.call_tool("first", json!({})),
        )
        .await?
        .unwrap_err();
        assert!(
            error
                .downcast_ref::<integrations::ExternalOutcomeUnknown>()
                .is_some(),
            "{mode}: {error}"
        );
        assert!(!error.to_string().contains("fixture-secret"));
        assert_eq!(server.state.calls.load(Ordering::SeqCst), 1, "{mode}");
        session.close().await;
        server.wait_deleted().await?;
    }
    Ok(())
}

#[tokio::test]
async fn cancellation_and_mismatched_response_ids_do_not_produce_success_or_leak_sessions()
-> Result<()> {
    for mode in ["hold-call", "wrong-id"] {
        let server = Server::start(mode).await?;
        let cancel = CancellationToken::new();
        let session = Session::open(&server.connector(), cancel.clone(), None).await?;
        let actor = tokio::spawn(async move {
            let result = session.call_tool("first", json!({})).await;
            session.close().await;
            result
        });
        server.state.entered.notified().await;
        if mode == "hold-call" {
            assert!(!actor.is_finished());
            cancel.cancel();
        }
        let error = tokio::time::timeout(std::time::Duration::from_secs(3), actor)
            .await??
            .unwrap_err();
        assert!(
            error
                .downcast_ref::<integrations::ExternalOutcomeUnknown>()
                .is_some()
        );
        server.wait_deleted().await?;
        assert_eq!(server.state.calls.load(Ordering::SeqCst), 1);
    }
    // Aborting the owning task must still close a session acquired during init.
    let server = Server::start("hold-call").await?;
    let c = server.connector();
    let actor = tokio::spawn(async move {
        let session = Session::open(&c, CancellationToken::new(), None).await?;
        session.call_tool("first", json!({})).await
    });
    server.state.entered.notified().await;
    actor.abort();
    let _ = actor.await;
    server.wait_deleted().await?;
    Ok(())
}

#[tokio::test]
async fn paginated_discovery_preserves_policies_and_rejects_invalid_schemas_and_cycles()
-> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    std::fs::create_dir_all(&root)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    let server = Server::start("pages").await?;
    app.store.put("connector", "fixture", server.connector())?;
    let connected = integrations::connect(&app, "fixture").await?;
    assert_eq!(connected["tools"].as_array().unwrap().len(), 2);
    assert!(
        connected["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["policy"] == "approval")
    );
    assert!(!connected.to_string().contains("fixture-secret"));
    assert_eq!(
        server
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r["method"] == "initialize")
            .count(),
        1
    );
    let mut stored = app.store.entity("connector", "fixture")?.unwrap();
    stored["tools"][0]["policy"] = json!("read");
    stored["tools"][1]["policy"] = json!("disabled");
    app.store.put("connector", "fixture", stored)?;
    let same = integrations::connect(&app, "fixture").await?;
    assert_eq!(same["tools"][0]["policy"], "read");
    assert_eq!(same["tools"][1]["policy"], "disabled");
    *server.state.mode.lock().unwrap() = "changed";
    assert_eq!(
        integrations::connect(&app, "fixture").await?["tools"][0]["policy"],
        "approval"
    );
    for mode in ["external-ref", "header-schema", "duplicate", "cursor-loop"] {
        *server.state.mode.lock().unwrap() = mode;
        assert!(
            integrations::connect(&app, "fixture").await.is_err(),
            "{mode}"
        );
        assert_eq!(
            app.store.entity("connector", "fixture")?.unwrap()["connected"],
            false
        );
    }
    Ok(())
}

#[tokio::test]
async fn late_discovery_never_overwrites_new_credentials_or_disconnects() -> Result<()> {
    for fail in [false, true] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        std::fs::create_dir_all(&root)?;
        let app = Workbench::open(temp.path().join("data"), root)?;
        let server = Server::start("hold-list").await?;
        app.store.put("connector", "fixture", server.connector())?;
        let worker = app.clone();
        let actor = tokio::spawn(async move { integrations::connect(&worker, "fixture").await });
        server.state.entered.notified().await;
        let mut fresh = server.connector();
        fresh["token"] = json!("new-secret");
        fresh["revision"] = json!("revoked");
        app.store.put("connector", "fixture", fresh.clone())?;
        if fail {
            *server.state.mode.lock().unwrap() = "external-ref";
        }
        server.state.release.notify_one();
        assert!(actor.await?.is_err());
        assert_eq!(app.store.entity("connector", "fixture")?, Some(fresh));
    }
    Ok(())
}

#[tokio::test]
async fn authority_revoked_during_handshake_and_cancelled_before_call_never_sends_effects()
-> Result<()> {
    use std::sync::atomic::AtomicBool;
    let server = Server::start("hold-init").await?;
    let authorized = Arc::new(AtomicBool::new(true));
    let current = authorized.clone();
    let check: codex_workbench::mcp::AuthorityCheck = Arc::new(move || {
        anyhow::ensure!(current.load(Ordering::SeqCst), "授权已撤销");
        Ok(())
    });
    let c = server.connector();
    let actor =
        tokio::spawn(async move { Session::open(&c, CancellationToken::new(), Some(check)).await });
    server.state.entered.notified().await;
    authorized.store(false, Ordering::SeqCst);
    server.state.release.notify_one();
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(3), actor)
            .await??
            .is_err()
    );
    assert_eq!(server.state.calls.load(Ordering::SeqCst), 0);
    server.wait_deleted().await?;
    let server = Server::start("json").await?;
    let cancel = CancellationToken::new();
    let session = Session::open(&server.connector(), cancel.clone(), None).await?;
    cancel.cancel();
    let error = session.call_tool("first", json!({})).await.unwrap_err();
    assert!(
        error
            .downcast_ref::<integrations::ExternalOutcomeUnknown>()
            .is_none()
    );
    assert_eq!(server.state.calls.load(Ordering::SeqCst), 0);
    session.close().await;
    server.wait_deleted().await?;
    Ok(())
}

#[tokio::test]
async fn tool_deadline_keeps_unknown_effects_without_replay() -> Result<()> {
    let server = Server::start("hold-call").await?;
    let session = Session::open(&server.connector(), CancellationToken::new(), None).await?;
    let start = std::time::Instant::now();
    let error = tokio::time::timeout(
        std::time::Duration::from_secs(34),
        session.call_tool("first", json!({})),
    )
    .await?
    .unwrap_err();
    assert!(start.elapsed() >= std::time::Duration::from_secs(29));
    assert!(
        error
            .downcast_ref::<integrations::ExternalOutcomeUnknown>()
            .is_some()
    );
    assert_eq!(server.state.calls.load(Ordering::SeqCst), 1);
    session.close().await;
    server.wait_deleted().await?;
    Ok(())
}

#[test]
fn inline_plugin_metadata_accepts_untrusted_mcp_hooks_without_native_components() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let raw = json!({"id":"fixture","name":"本地插件","version":" 1.2.3 ","description":"description","skills":[{"name":"review","content":"# legacy"}],"connector":false});
    let parsed = codex_workbench::plugins::prepare_manifest(raw.clone(), temp.path())?;
    assert_eq!(parsed["id"], raw["id"]);
    assert_eq!(parsed["name"], raw["name"]);
    assert_eq!(parsed["skills"], raw["skills"]);
    assert_eq!(parsed["version"], "1.2.3");
    for extra in ["mcpServers", "apps", "extensions"] {
        let mut invalid = raw.clone();
        invalid[extra] = json!({});
        assert!(codex_workbench::plugins::prepare_manifest(invalid, temp.path()).is_err());
    }
    let mut hooks = raw.clone();
    hooks["hooks"] = json!({"PreToolUse":[{"hooks":[{"type":"mcp_tool","server":"fixture","tool":"guard","input":{},"timeout":2}]}]});
    assert_eq!(
        codex_workbench::plugins::prepare_manifest(hooks.clone(), temp.path())?["hooks"],
        hooks["hooks"]
    );
    hooks["hooks"] =
        json!({"PreToolUse":[{"hooks":[{"type":"command","command":"echo allowed"}]}]});
    assert!(codex_workbench::plugins::prepare_manifest(hooks.clone(), temp.path()).is_ok());
    hooks["hooks"]["PreToolUse"][0]["hooks"][0]["async"] = json!(true);
    assert!(codex_workbench::plugins::prepare_manifest(hooks.clone(), temp.path()).is_ok());
    hooks["hooks"]["PreToolUse"][0]["hooks"][0] =
        json!({"type":"mcp_tool","server":"fixture","tool":"guard","async":true});
    assert!(codex_workbench::plugins::prepare_manifest(hooks.clone(), temp.path()).is_ok());
    hooks["hooks"]["PreToolUse"][0]["hooks"][0]["async"] = json!("true");
    assert!(codex_workbench::plugins::prepare_manifest(hooks, temp.path()).is_err());
    let mut bad = raw;
    bad["version"] = json!(12);
    assert!(codex_workbench::plugins::prepare_manifest(bad, temp.path()).is_err());
    assert!(!temp.path().join("plugins").exists());
    Ok(())
}
