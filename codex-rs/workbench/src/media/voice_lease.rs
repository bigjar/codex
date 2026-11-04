//! One microphone/Realtime owner for all windows and browser tabs of this host.
//! Expiration is not proof that an old browser stopped its media tracks: expired
//! or pre-restart leases stay blocked until owner release or explicit resolution.
use crate::{
    Workbench,
    types::{now, valid_id},
    workspace::Scope,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::sync::OnceLock;
fn epoch() -> &'static str {
    static EPOCH: OnceLock<String> = OnceLock::new();
    EPOCH.get_or_init(|| uuid::Uuid::new_v4().to_string())
}
fn public(mut lease: Value) -> Value {
    if let Some(value) = lease.as_object_mut() {
        value.remove("lease_token");
    }
    lease
}
fn current(app: &Workbench) -> Result<Option<Value>> {
    let Some(mut lease) = app.store.entity("voice_lease", "current")? else {
        return Ok(None);
    };
    if lease["status"] == "active" {
        let expired = lease["expires_at"]
            .as_str()
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            .is_none_or(|expires| expires <= chrono::Utc::now());
        if lease["epoch"] != epoch() || expired {
            lease["status"] = json!(if lease["epoch"] != epoch() {
                "unknown"
            } else {
                "expired"
            });
            app.store.put("voice_lease", "current", lease.clone())?;
        }
    }
    Ok(Some(lease))
}
fn verify(lease: &Value, body: &Value) -> Result<()> {
    for key in ["instance_id", "generation", "lease_token"] {
        ensure!(
            body[key].is_string() && body[key] == lease[key],
            "语音租约不属于此窗口/代次"
        );
    }
    if let Some(purpose) = body.get("purpose") {
        ensure!(
            purpose.as_str() == Some(lease["purpose"].as_str().unwrap_or("voice")),
            "语音租约用途不一致，请先停止原录音"
        );
    }
    Ok(())
}
pub async fn handle(app: &Workbench, method: &str, body: &Value) -> Result<Value> {
    let action = if method == "POST" {
        body["action"].as_str().context("语音租约动作无效")?
    } else {
        ""
    };
    // Wait for configuration before taking the short lease mutex: slow host
    // configuration/SSH work must never block another owner's heartbeats.
    let _configuration = if matches!(action, "acquire" | "transfer") {
        Some(app.configuration_gate.acquire().await?)
    } else {
        None
    };
    static GATE: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    let _gate = GATE
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let prior = current(app)?;
    if method == "GET" {
        return Ok(json!({"lease":prior.map(public)}));
    }
    ensure!(method == "POST", "语音所有权接口不存在");
    if action == "recovery-read" {
        let scope = Scope::resolve(
            app,
            body["project_id"].as_str().unwrap_or(""),
            body["thread_id"].as_str().unwrap_or(""),
        )?;
        crate::workspace::project_roots::fingerprint(app, &scope.project, &scope.root)?;
        let key = crate::types::sha(
            json!([scope.project, scope.thread, scope.root])
                .to_string()
                .as_bytes(),
        );
        return Ok(
            json!({"recovery":app.store.entity("voice_recovery",&key)?.map(|value|value["data"].clone())}),
        );
    }
    if action == "acquire" {
        let instance = body["instance_id"]
            .as_str()
            .filter(|value| valid_id(value))
            .context("语音窗口实例无效")?;
        let project = body["project_id"].as_str().context("语音项目无效")?;
        let purpose = body["purpose"].as_str().unwrap_or("voice");
        ensure!(matches!(purpose, "voice" | "dictation"), "语音租约用途无效");
        ensure!(
            body.get("purpose").is_none_or(Value::is_string),
            "语音租约用途无效"
        );
        let thread = if purpose == "dictation" {
            ensure!(
                body.get("thread_id")
                    .is_none_or(|value| value.is_null() || value.is_string()),
                "语音输入聊天标识无效"
            );
            body["thread_id"].as_str().unwrap_or("")
        } else {
            body["thread_id"]
                .as_str()
                .filter(|value| !value.is_empty())
                .context("请先建立语音聊天")?
        };
        let scope = Scope::resolve(app, project, thread)?;
        ensure!(body["root"] == json!(scope.root), "语音工作目录已变化");
        let project_fingerprint =
            crate::workspace::project_roots::fingerprint(app, project, &scope.root)?;
        if purpose == "dictation" {
            ensure!(
                body["expected_project_fingerprint"].as_str() == Some(project_fingerprint.as_str()),
                "语音输入项目目录授权与审核时不一致"
            );
        } else if let Some(expected) = body["expected_project_fingerprint"].as_str() {
            ensure!(
                expected == project_fingerprint,
                "语音项目目录授权与审核时不一致"
            );
        }
        if let Some(lease) = prior.as_ref().filter(|lease| lease["status"] != "released") {
            return Ok(json!({"acquired":false,"lease":public(lease.clone())}));
        }
        let now = chrono::Utc::now();
        let title = if thread.is_empty() {
            Some(json!("语音输入"))
        } else {
            app.store
                .entity("thread", thread)?
                .map(|t| t["title"].clone())
        };
        let lease = json!({"status":"active","purpose":purpose,"instance_id":instance,"generation":uuid::Uuid::new_v4().to_string(),"lease_token":format!("{}{}",uuid::Uuid::new_v4().simple(),uuid::Uuid::new_v4().simple()),"epoch":epoch(),"project_id":project,"thread_id":thread,"root":scope.root,"project_fingerprint":project_fingerprint,"title":title,"acquired_at":now.to_rfc3339(),"expires_at":(now+chrono::Duration::seconds(10)).to_rfc3339()});
        app.store.put("voice_lease", "current", lease.clone())?;
        return Ok(json!({"acquired":true,"lease":lease}));
    }
    let mut lease = prior.context("没有当前语音租约")?;
    match action {
        "heartbeat" | "verify" => {
            verify(&lease, body)?;
            ensure!(
                lease["status"] == "active" && lease["epoch"] == epoch(),
                "原语音租约已过期或宿主重启，请先停止旧窗口"
            );
            let scope = Scope::resolve(
                app,
                lease["project_id"].as_str().unwrap_or(""),
                lease["thread_id"].as_str().unwrap_or(""),
            )?;
            ensure!(lease["root"] == json!(scope.root), "语音聊天目录已变化");
            if let Some(expected) = lease["project_fingerprint"].as_str() {
                ensure!(
                    crate::workspace::project_roots::fingerprint(app, &scope.project, &scope.root)?
                        == expected,
                    "语音项目目录授权或身份已变化"
                );
            }
            if action == "heartbeat" {
                lease["expires_at"] =
                    json!((chrono::Utc::now() + chrono::Duration::seconds(10)).to_rfc3339());
                app.store.put("voice_lease", "current", lease.clone())?;
            }
        }
        "release" => {
            verify(&lease, body)?;
            lease["status"] = json!("released");
            lease["closed_at"] = json!(now());
            app.store.put("voice_lease", "current", lease.clone())?;
        }
        "transfer" => {
            verify(&lease, body)?;
            ensure!(
                lease["purpose"].as_str().unwrap_or("voice") == "voice",
                "语音输入不能转移为会话；请先结束录音"
            );
            ensure!(
                lease["status"] == "active" && body["reviewed"] == true,
                "语音目标切换必须先核对确认"
            );
            let scope = Scope::resolve(
                app,
                body["project_id"].as_str().unwrap_or(""),
                body["thread_id"]
                    .as_str()
                    .filter(|thread| !thread.is_empty())
                    .context("目标语音聊天无效")?,
            )?;
            ensure!(body["root"] == json!(scope.root), "目标聊天工作目录已变化");
            let fingerprint =
                crate::workspace::project_roots::fingerprint(app, &scope.project, &scope.root)?;
            if let Some(expected) = body["expected_project_fingerprint"].as_str() {
                ensure!(
                    expected == fingerprint,
                    "目标项目目录授权或身份与审核时不一致"
                );
            }
            lease["project_id"] = json!(scope.project);
            lease["thread_id"] = json!(scope.thread);
            lease["root"] = json!(scope.root);
            lease["project_fingerprint"] = json!(fingerprint);
            lease["title"] = app
                .store
                .entity("thread", &scope.thread)?
                .map(|item| item["title"].clone())
                .unwrap_or(Value::Null);
            lease["expires_at"] =
                json!((chrono::Utc::now() + chrono::Duration::seconds(10)).to_rfc3339());
            app.store.put("voice_lease", "current", lease.clone())?;
        }
        "recovery" => {
            verify(&lease, body)?;
            ensure!(lease["status"] == "active", "语音所有权已失效");
            if let Some(expected) = lease["project_fingerprint"].as_str() {
                let scope = Scope::resolve(
                    app,
                    lease["project_id"].as_str().unwrap_or(""),
                    lease["thread_id"].as_str().unwrap_or(""),
                )?;
                ensure!(
                    crate::workspace::project_roots::fingerprint(app, &scope.project, &scope.root)?
                        == expected,
                    "语音恢复目标的项目目录授权或身份已变化"
                );
            }
            ensure!(
                ["project_id", "thread_id", "root"]
                    .iter()
                    .all(|key| body[*key] == lease[*key]),
                "语音恢复记录的目标已切换，拒绝写入另一聊天"
            );
            let recovery = &body["recovery"];
            ensure!(
                recovery["text"]
                    .as_str()
                    .is_some_and(|value| value.len() <= 240000)
                    && recovery["requestId"].as_str().is_some_and(valid_id)
                    && recovery["status"]
                        .as_str()
                        .is_some_and(|value| value.len() <= 40),
                "语音恢复记录无效"
            );
            let key = crate::types::sha(
                json!([lease["project_id"], lease["thread_id"], lease["root"]])
                    .to_string()
                    .as_bytes(),
            );
            app.store.put("voice_recovery",&key,json!({"project_id":lease["project_id"],"thread_id":lease["thread_id"],"root":lease["root"],"data":recovery,"updated_at":now()}))?;
        }
        "resolve" => {
            ensure!(
                body["reviewed"] == true
                    && matches!(lease["status"].as_str(), Some("unknown" | "expired")),
                "请先明确停止旧窗口语音或核对过期租约"
            );
            let note = body["note"]
                .as_str()
                .context("请记录旧窗口已关闭的核对结果")?;
            ensure!(
                (12..=1000).contains(&note.chars().count()),
                "核对说明需12–1000字"
            );
            ensure!(body["generation"] == lease["generation"], "语音租约已变化");
            lease["status"] = json!("released");
            lease["resolution"] = json!({"note":note,"reviewed":true,"at":now()});
            app.store.put("voice_lease", "current", lease.clone())?;
        }
        _ => anyhow::bail!("语音租约动作不存在"),
    }
    Ok(json!({"lease":public(lease)}))
}
