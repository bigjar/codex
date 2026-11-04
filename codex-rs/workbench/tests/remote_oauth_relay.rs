#![allow(clippy::unwrap_used)]
//! Real authenticated local/remote HTTP hosts and a fake remote OAuth API. The
//! native callback leg is independently exercised in oauth_relay.rs because two
//! logical machines on one OS cannot both bind the same literal redirect port.
use anyhow::Result;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::State,
    http::{Request, StatusCode},
    response::IntoResponse,
};
use codex_workbench::{Workbench, remote_hosts};
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use tokio::sync::Notify;
const HOST: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const TOKEN: &str = "synthetic-peer-token";
#[derive(Default)]
struct Peer {
    authorization: Mutex<String>,
    issued: Mutex<String>,
    callbacks: AtomicUsize,
    auth_starts: AtomicUsize,
    connects: AtomicUsize,
    queries: Mutex<Vec<String>>,
    hold: AtomicBool,
    entered: Notify,
    release: Notify,
}
async fn peer(State(state): State<Arc<Peer>>, request: Request<Body>) -> axum::response::Response {
    assert_eq!(
        request.headers().get("x-workbench-desktop-token").unwrap(),
        TOKEN
    );
    assert!(request.headers().get("cookie").is_none());
    assert!(request.headers().get("authorization").is_none());
    // Match the real host dispatcher, so encoded aliases cannot hide behind a
    // fake peer 404 while the proxy incorrectly forwards the sensitive request.
    let path = request
        .uri()
        .path()
        .trim_end_matches('/')
        .split('/')
        .map(|part| {
            percent_encoding::percent_decode_str(part)
                .decode_utf8()
                .unwrap()
                .into_owned()
        })
        .collect::<Vec<_>>()
        .join("/");
    if path == "/api/host-identity" {
        return axum::Json(json!({"host_id":HOST,"protocol":1})).into_response();
    }
    assert_eq!(
        request
            .headers()
            .get("x-workbench-expected-host-id")
            .unwrap(),
        HOST
    );
    if path == "/api/remote-hosts/child/connect" {
        state.connects.fetch_add(1, Ordering::SeqCst);
        return axum::Json(json!({"status":"connected"})).into_response();
    }
    if path.ends_with("/oauth/callback") {
        assert_eq!(
            request.uri().path(),
            "/api/integrations/connectors/owned/oauth/callback"
        );
        assert!(request.uri().query().is_none());
        let body: Value =
            serde_json::from_slice(&to_bytes(request.into_body(), 20000).await.unwrap()).unwrap();
        assert_eq!(body["operation_id"], "oauth-remote");
        assert_eq!(body["connector_revision"], "revision-remote");
        let callback = codex_workbench::oauth_callback::Callback::from_authorization(
            &state.authorization.lock().unwrap(),
        )
        .unwrap();
        let raw = body["query"].as_str().unwrap();
        let digest = callback.query_digest(raw).unwrap();
        state.callbacks.fetch_add(1, Ordering::SeqCst);
        state.queries.lock().unwrap().push(raw.into());
        state.entered.notify_one();
        if state.hold.load(Ordering::SeqCst) {
            state.release.notified().await;
        }
        return axum::Json(json!({"connector_id":"owned","operation_id":"oauth-remote","connector_revision":"revision-remote","status":"delivered","query_digest":digest,"no_replay":true})).into_response();
    }
    if path.ends_with("/oauth") || path.ends_with("/oauth/start") {
        if request.method() == reqwest::Method::POST && path.ends_with("/oauth/start") {
            state.auth_starts.fetch_add(1, Ordering::SeqCst);
        }
        return axum::Json(json!({"id":"owned","connector_id":"owned","operation_id":"oauth-remote","connector_revision":"revision-remote","status":"waiting","authorization_issued_at":state.issued.lock().unwrap().clone(),"authorization_url":state.authorization.lock().unwrap().clone()})).into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}
struct Fixture {
    _temp: tempfile::TempDir,
    app: Arc<Workbench>,
    peer: Arc<Peer>,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
    profile: String,
    revision: Value,
    connection: Value,
    client: reqwest::Client,
    cookie: String,
    redirect: String,
}
impl Fixture {
    async fn new(occupied: bool) -> Result<(Self, Option<tokio::net::TcpListener>)> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let redirect = format!("http://{}/callback/owned-token", listener.local_addr()?);
        let occupied = if occupied {
            Some(listener)
        } else {
            drop(listener);
            None
        };
        let mut authorization = url::Url::parse("https://provider.invalid/authorize")?;
        authorization
            .query_pairs_mut()
            .append_pair("redirect_uri", &redirect)
            .append_pair("state", "remote-state");
        let peer = Arc::new(Peer::default());
        *peer.authorization.lock().unwrap() = authorization.to_string();
        *peer.issued.lock().unwrap() = codex_workbench::types::now();
        let remote = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let remote_origin = format!("http://{}", remote.local_addr()?);
        let state = peer.clone();
        let server = tokio::spawn(async move {
            axum::serve(
                remote,
                Router::new().fallback(crate::peer).with_state(state),
            )
            .await
        });
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        std::fs::create_dir(&root)?;
        let app = Workbench::open(temp.path().join("data"), root)?;
        let created=remote_hosts::handle(app.clone(),"POST",&[],json!({"revision":null,"profile":{"name":"remote OAuth fixture","transport":"https","url":remote_origin,"expected_host_id":HOST,"token":TOKEN,"ssh_host":"","ssh_user":""}})).await?;
        let profile = created["profile"]["id"].as_str().unwrap().to_owned();
        let revision = created["revision"].clone();
        let connection = remote_hosts::handle(
            app.clone(),
            "POST",
            &[&profile, "connect"],
            json!({"revision":revision,"reviewed":true}),
        )
        .await?;
        let (client, cookie) = authorized(&connection).await?;
        Ok((
            Self {
                _temp: temp,
                app,
                peer,
                server,
                profile,
                revision,
                connection,
                client,
                cookie,
                redirect,
            },
            occupied,
        ))
    }
    async fn status(&self, start: bool) -> Result<Value> {
        let path = if start {
            "/api/integrations/connectors/owned/oauth/start"
        } else {
            "/api/integrations/connectors/owned/oauth"
        };
        let url = format!("{}{path}", self.connection["origin"].as_str().unwrap());
        let request = if start {
            self.client.post(url).json(&json!({}))
        } else {
            self.client.get(url)
        };
        let response = request.header("cookie", &self.cookie).send().await?;
        assert!(response.status().is_success());
        assert_eq!(response.headers()["referrer-policy"], "no-referrer");
        Ok(response.json().await?)
    }
    async fn disconnect(&self) -> Result<()> {
        remote_hosts::handle(
            self.app.clone(),
            "POST",
            &[&self.profile, "disconnect"],
            json!({"generation":self.connection["generation"]}),
        )
        .await?;
        Ok(())
    }
    async fn reconnect(&mut self) -> Result<()> {
        self.connection = remote_hosts::handle(
            self.app.clone(),
            "POST",
            &[&self.profile, "connect"],
            json!({"revision":self.revision,"reviewed":true}),
        )
        .await?;
        let (client, cookie) = authorized(&self.connection).await?;
        self.client = client;
        self.cookie = cookie;
        Ok(())
    }
    async fn close(&self) {
        remote_hosts::shutdown(&self.app).await;
        self.peer.release.notify_waiters();
        self.server.abort();
    }
}
async fn authorized(connection: &Value) -> Result<(reqwest::Client, String)> {
    let origin = url::Url::parse(connection["origin"].as_str().unwrap())?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve(
            origin.host_str().unwrap(),
            std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, origin.port().unwrap())),
        )
        .build()?;
    let bootstrap = client
        .get(connection["url"].as_str().unwrap())
        .send()
        .await?
        .text()
        .await?;
    let token = bootstrap
        .split("const bootstrapToken=")
        .nth(1)
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let token: String = serde_json::from_str(token)?;
    let response = client
        .post(format!(
            "{}/__remote/ready",
            origin.origin().ascii_serialization()
        ))
        .header("origin", origin.origin().ascii_serialization())
        .header("x-nexus-bootstrap", token)
        .send()
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let cookie = response.headers()["set-cookie"]
        .to_str()?
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    Ok((client, cookie))
}
fn callback(redirect: &str, state: &str, code: &str) -> Result<String> {
    let mut url = url::Url::parse(redirect)?;
    url.query_pairs_mut()
        .append_pair("state", state)
        .append_pair("code", code);
    Ok(url.to_string())
}
#[tokio::test]
async fn encoded_or_trailing_control_routes_are_rejected_before_oauth_or_next_hop_effects()
-> Result<()> {
    let (f, _) = Fixture::new(false).await?;
    for path in [
        "/api/integrations/connectors/owned/%6fauth/start",
        "/api/integrations/%63onnectors/owned/oauth/start",
        "/api/%69ntegrations/connectors/owned/oauth/start",
        "/%61pi/integrations/connectors/owned/oauth/start",
        "/api/integrations/connectors/%6fwned/oauth/start",
        "/api/integrations/connectors/owned/oauth/%73tart",
        "/api/integrations/connectors/owned/oauth/start/",
        "/api/remote-hosts/child/%63onnect",
        "/api/%72emote-hosts/child/connect",
        "/api/remote-hosts/child/connect/",
    ] {
        let response = f
            .client
            .post(format!(
                "{}{path}",
                f.connection["origin"].as_str().unwrap()
            ))
            .header("cookie", &f.cookie)
            .json(&json!({"revision":"fixture","reviewed":true}))
            .send()
            .await?;
        assert!(
            response.status().is_client_error(),
            "control alias reached the peer: {path}"
        );
        let value: Value = response.json().await?;
        assert!(value.get("authorization_url").is_none());
        assert_eq!(
            f.peer.auth_starts.load(Ordering::SeqCst),
            0,
            "OAuth triggered by {path}"
        );
        assert_eq!(
            f.peer.connects.load(Ordering::SeqCst),
            0,
            "next hop triggered by {path}"
        );
        assert_eq!(f.peer.callbacks.load(Ordering::SeqCst), 0);
    }
    let target = url::Url::parse(&f.redirect)?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", target.port().unwrap())).await?;
    f.close().await;
    drop(listener);
    Ok(())
}
#[tokio::test]
async fn real_remote_proxy_keeps_authorization_uri_and_forwards_one_scoped_redacted_callback()
-> Result<()> {
    let (f, _) = Fixture::new(false).await?;
    let status = f.status(true).await?;
    assert_eq!(f.peer.auth_starts.load(Ordering::SeqCst), 1);
    assert_eq!(
        status["authorization_url"],
        f.peer.authorization.lock().unwrap().as_str()
    );
    assert_eq!(status["remote_callback"]["status"], "ready");
    let client = reqwest::Client::builder().no_proxy().build()?;
    assert_eq!(
        client
            .get(callback(&f.redirect, "wrong", "secret")?)
            .send()
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        client
            .get(callback(&f.redirect, "remote-state", "secret")?)
            .header("host", "localhost:1")
            .send()
            .await?
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .get(callback(&f.redirect, "remote-state", "secret")?)
            .header("origin", "http://foreign.invalid")
            .send()
            .await?
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .get(callback(&f.redirect, "remote-state", "secret")?)
            .header("origin", axum::http::HeaderValue::from_bytes(&[255])?)
            .send()
            .await?
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(f.peer.callbacks.load(Ordering::SeqCst), 0);
    let query = callback(&f.redirect, "remote-state", "REMOTE_SECRET_CODE")?;
    let response = client.get(&query).send().await?;
    assert!(response.status().is_success());
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    assert!(!response.text().await?.contains("REMOTE_SECRET_CODE"));
    assert_eq!(f.peer.callbacks.load(Ordering::SeqCst), 1);
    assert!(client.get(&query).send().await?.status().is_success());
    assert_eq!(f.peer.callbacks.load(Ordering::SeqCst), 1);
    assert_eq!(
        client
            .get(callback(&f.redirect, "remote-state", "DIFFERENT_CODE")?)
            .send()
            .await?
            .status(),
        StatusCode::CONFLICT
    );
    let inspect = f.status(false).await?;
    assert!(inspect.get("authorization_url").is_none());
    assert_eq!(inspect["remote_callback"]["status"], "delivered");
    let records = serde_json::to_string(&f.app.store.entities("remote_oauth_callback")?)?;
    assert!(!records.contains("REMOTE_SECRET_CODE"));
    assert!(!records.contains("remote-state"));
    assert_eq!(f.peer.callbacks.load(Ordering::SeqCst), 1);
    f.close().await;
    Ok(())
}
#[tokio::test]
async fn expired_remote_authorization_never_reopens_the_same_callback_port() -> Result<()> {
    let (f, _) = Fixture::new(false).await?;
    *f.peer.issued.lock().unwrap() =
        (chrono::Utc::now() - chrono::Duration::seconds(181)).to_rfc3339();
    let status = f.status(false).await?;
    assert!(status.get("authorization_url").is_none());
    assert!(status["remote_callback_error"].is_string());
    let target = url::Url::parse(&f.redirect)?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", target.port().unwrap())).await?;
    assert_eq!(f.peer.callbacks.load(Ordering::SeqCst), 0);
    f.close().await;
    drop(listener);
    Ok(())
}
#[tokio::test]
async fn occupied_port_never_publishes_the_remote_link_or_stops_a_foreign_listener() -> Result<()> {
    let (f, occupied) = Fixture::new(true).await?;
    let status = f.status(true).await?;
    assert!(status.get("authorization_url").is_none());
    assert!(status["remote_callback_error"].is_string());
    let listener = occupied.unwrap();
    assert!(
        tokio::net::TcpStream::connect(listener.local_addr()?)
            .await
            .is_ok()
    );
    assert_eq!(f.peer.callbacks.load(Ordering::SeqCst), 0);
    f.close().await;
    assert!(
        tokio::net::TcpStream::connect(listener.local_addr()?)
            .await
            .is_ok()
    );
    Ok(())
}
#[tokio::test]
async fn disconnected_unknown_callback_is_durable_and_reconnect_only_inspects_without_reopening_or_resending()
-> Result<()> {
    let (mut f, _) = Fixture::new(false).await?;
    assert_eq!(f.status(true).await?["remote_callback"]["status"], "ready");
    f.peer.hold.store(true, Ordering::SeqCst);
    let url = callback(&f.redirect, "remote-state", "UNKNOWN_REMOTE_CODE")?;
    let request = tokio::spawn(async move {
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(url)
            .send()
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), f.peer.entered.notified()).await?;
    f.disconnect().await?;
    let _ = request.await;
    for _ in 0..100 {
        if f.app
            .store
            .entities("remote_oauth_callback")?
            .first()
            .is_some_and(|record| record["status"] == "unknown")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        f.app.store.entities("remote_oauth_callback")?[0]["status"],
        "unknown"
    );
    f.reconnect().await?;
    let inspected = f.status(false).await?;
    assert!(inspected.get("authorization_url").is_none());
    assert_eq!(inspected["remote_callback"]["status"], "unknown");
    assert!(inspected["remote_callback_error"].is_string());
    assert_eq!(f.peer.callbacks.load(Ordering::SeqCst), 1);
    assert!(
        !serde_json::to_string(&f.app.store.entities("remote_oauth_callback")?)?
            .contains("UNKNOWN_REMOTE_CODE")
    );
    f.close().await;
    Ok(())
}
