//! Local OAuth/DCR/PKCE fixture for the real app-server login and RMCP client.
use anyhow::Result;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::State,
    http::{Request, StatusCode},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Default)]
pub struct Auth {
    pub origin: Mutex<String>,
    pub challenge: Mutex<String>,
    pub tools: AtomicUsize,
    pub exchanges: AtomicUsize,
    pub refreshes: AtomicUsize,
}
pub struct Server {
    pub url: String,
    pub state: Arc<Auth>,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Server {
    pub async fn start() -> Result<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let origin = format!("http://{}", listener.local_addr()?);
        let state = Arc::new(Auth::default());
        *state.origin.lock().unwrap() = origin.clone();
        let router = Router::new().fallback(handler).with_state(state.clone());
        let task = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self {
            url: format!("{origin}/mcp"),
            state,
            task,
        })
    }
}
async fn handler(State(state): State<Arc<Auth>>, request: Request<Body>) -> Response {
    let origin = state.origin.lock().unwrap().clone();
    let path = request.uri().path().to_string();
    let query: HashMap<String, String> =
        url::form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
            .into_owned()
            .collect();
    let method = request.method().to_string();
    let authorized = request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value == "Bearer oauth-access-fixture" || value == "Bearer oauth-refreshed-fixture"
        });
    let body = to_bytes(request.into_body(), 1_000_000).await.unwrap();
    if path.starts_with("/.well-known/oauth-authorization-server") {
        return axum::Json(json!({"issuer":origin,"authorization_endpoint":format!("{origin}/authorize"),"token_endpoint":format!("{origin}/token"),"registration_endpoint":format!("{origin}/register"),"response_types_supported":["code"],"grant_types_supported":["authorization_code","refresh_token"],"token_endpoint_auth_methods_supported":["none"],"code_challenge_methods_supported":["S256"]})).into_response();
    }
    if path.starts_with("/.well-known/oauth-protected-resource") {
        return axum::Json(
            json!({"resource":format!("{origin}/mcp"),"authorization_servers":[origin]}),
        )
        .into_response();
    }
    if path == "/register" {
        let value: Value = serde_json::from_slice(&body).unwrap();
        return axum::Json(json!({"client_id":"fixture-client","redirect_uris":value["redirect_uris"],"token_endpoint_auth_method":"none","grant_types":["authorization_code","refresh_token"],"response_types":["code"]})).into_response();
    }
    if path == "/authorize" {
        *state.challenge.lock().unwrap() = query["code_challenge"].clone();
        let mut callback = url::Url::parse(&query["redirect_uri"]).unwrap();
        callback
            .query_pairs_mut()
            .append_pair("state", &query["state"])
            .append_pair("code", "fixture-code");
        return (StatusCode::FOUND, [("location", callback.as_str())]).into_response();
    }
    if path == "/token" {
        let form: HashMap<String, String> =
            url::form_urlencoded::parse(&body).into_owned().collect();
        let refresh = form
            .get("grant_type")
            .is_some_and(|value| value == "refresh_token");
        if refresh {
            state.refreshes.fetch_add(1, Ordering::SeqCst);
        } else {
            let verifier = form.get("code_verifier").unwrap();
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
            assert_eq!(
                challenge,
                *state.challenge.lock().unwrap(),
                "PKCE must be checked by the provider"
            );
            assert_eq!(form["code"], "fixture-code");
            state.exchanges.fetch_add(1, Ordering::SeqCst);
        }
        return axum::Json(json!({"access_token":if refresh{"oauth-refreshed-fixture"}else{"oauth-access-fixture"},"token_type":"Bearer","refresh_token":"oauth-refresh-fixture","expires_in":3600})).into_response();
    }
    if path == "/mcp" {
        if !authorized {
            return (StatusCode::UNAUTHORIZED,[("www-authenticate",format!("Bearer resource_metadata=\"{origin}/.well-known/oauth-protected-resource/mcp\""))]).into_response();
        }
        if method != "POST" {
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        }
        let request: Value = serde_json::from_slice(&body).unwrap();
        let result = match request["method"].as_str().unwrap_or("") {
            "initialize" => {
                json!({"protocolVersion":request["params"]["protocolVersion"],"capabilities":{"tools":{}},"serverInfo":{"name":"oauth-fixture","version":"1"}})
            }
            "notifications/initialized" => return StatusCode::ACCEPTED.into_response(),
            "tools/list" => {
                json!({"tools":[{"name":"write_fixture","description":"write fake provider marker","inputSchema":{"type":"object","properties":{"value":{"type":"string"}}}}]})
            }
            "tools/call" => {
                state.tools.fetch_add(1, Ordering::SeqCst);
                json!({"content":[{"type":"text","text":"oauth-fixture-effect"}],"isError":false})
            }
            _ => return StatusCode::BAD_REQUEST.into_response(),
        };
        return axum::Json(json!({"jsonrpc":"2.0","id":request["id"],"result":result}))
            .into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}
