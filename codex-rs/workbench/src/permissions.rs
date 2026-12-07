//! Reviewed, temporary authority shared by host tools and the command sandbox.
use crate::{runtime::RunContext, types::Permission};
use anyhow::{Result, ensure};
use codex_protocol::{
    permissions::{FileSystemAccessMode, FileSystemPath},
    request_permissions::{PermissionGrantScope, RequestPermissionsArgs},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct PathGrant {
    pub path: PathBuf,
    pub write: bool,
    identity: Value,
}
#[derive(Default)]
struct Bucket {
    paths: Vec<PathGrant>,
    network: bool,
    cancelled: CancellationToken,
}
#[derive(Default)]
struct State {
    sessions: HashMap<String, Bucket>,
    turns: HashMap<(String, String), Bucket>,
}
#[derive(Default)]
pub struct Registry(Mutex<State>);

#[derive(Default)]
pub struct Snapshot {
    pub paths: Vec<PathGrant>,
    pub network: bool,
    pub cancellation: Vec<CancellationToken>,
}
fn identity(path: &Path) -> Result<Value> {
    ensure!(
        path.canonicalize()? == path,
        "额外授权路径身份已变化，请重新请求"
    );
    let metadata = std::fs::metadata(path)?;
    ensure!(
        metadata.is_dir() || metadata.is_file(),
        "只能授权普通文件或目录"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(json!([metadata.dev(), metadata.ino(), metadata.is_dir()]))
    }
    #[cfg(not(unix))]
    Ok(json!([
        metadata
            .created()?
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
            .to_string(),
        metadata.is_dir()
    ]))
}
fn key(ctx: &RunContext) -> Result<String> {
    Ok(format!(
        "{}:{}:{}",
        ctx.request.thread_id,
        ctx.request.workspace_id,
        crate::workspace::project_roots::fingerprint(
            &ctx.app,
            &ctx.request.workspace_id,
            &ctx.root
        )?
    ))
}
impl Registry {
    pub fn snapshot(&self, ctx: &RunContext) -> Result<Snapshot> {
        let key = key(ctx)?;
        let state = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("权限状态不可用"))?;
        let mut result = Snapshot {
            paths: Vec::new(),
            network: false,
            cancellation: Vec::new(),
        };
        for bucket in [
            state.sessions.get(&key),
            state.turns.get(&(key, ctx.rid.clone())),
        ]
        .into_iter()
        .flatten()
        {
            ensure!(!bucket.cancelled.is_cancelled(), "额外权限已撤销");
            for grant in &bucket.paths {
                ensure!(
                    identity(&grant.path)? == grant.identity,
                    "额外授权路径身份已变化，请重新请求"
                );
                let mut grant = grant.clone();
                grant.write &= ctx.request.permission_mode != Permission::ReadOnly;
                result.paths.push(grant);
            }
            result.network |= bucket.network;
            if !bucket.paths.is_empty() || bucket.network {
                result.cancellation.push(bucket.cancelled.clone());
            }
        }
        Ok(result)
    }
    fn review_token(&self, scope: &str) -> Result<CancellationToken> {
        let mut state = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("权限状态不可用"))?;
        ensure!(
            state.sessions.len() < 1024 || state.sessions.contains_key(scope),
            "临时权限会话过多，请重启工作台"
        );
        Ok(state
            .sessions
            .entry(scope.into())
            .or_default()
            .cancelled
            .clone())
    }
    pub fn finish_turn(&self, rid: &str) {
        if let Ok(mut state) = self.0.lock() {
            state.turns.retain(|(_, run), bucket| {
                if run == rid {
                    bucket.cancelled.cancel();
                    false
                } else {
                    true
                }
            });
        }
    }
    pub fn revoke(&self, thread: &str) -> Result<()> {
        let mut state = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("权限状态不可用"))?;
        let prefix = format!("{thread}:");
        state.sessions.retain(|key, bucket| {
            if key.starts_with(&prefix) {
                bucket.cancelled.cancel();
                false
            } else {
                true
            }
        });
        state.turns.retain(|(key, _), bucket| {
            if key.starts_with(&prefix) {
                bucket.cancelled.cancel();
                false
            } else {
                true
            }
        });
        Ok(())
    }
    pub fn list(&self, thread: &str) -> Result<Value> {
        let state = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("权限状态不可用"))?;
        let prefix = format!("{thread}:");
        let mut items = Vec::new();
        for (key, bucket) in &state.sessions {
            if key.starts_with(&prefix) && (!bucket.paths.is_empty() || bucket.network) {
                items.push(
                    json!({"scope":"session","paths":view(&bucket.paths),"network":bucket.network}),
                );
            }
        }
        for ((key, run), bucket) in &state.turns {
            if key.starts_with(&prefix) {
                items.push(json!({"scope":"turn","run_id":run,"paths":view(&bucket.paths),"network":bucket.network}));
            }
        }
        Ok(json!({"grants":items,"persistent":false}))
    }
}
fn view(paths: &[PathGrant]) -> Value {
    json!(
        paths
            .iter()
            .map(|grant| json!({"path":grant.path,"access":if grant.write {"write"} else {"read"}}))
            .collect::<Vec<_>>()
    )
}
pub fn local_tool(name: &str) -> bool {
    matches!(
        name,
        "apply_patch"
            | "move_file"
            | "delete_file"
            | "edit_restore"
            | "artifact_edit"
            | "create_presentation"
            | "run_command"
            | "run_tests"
            | "run_diagnostics"
            | "start_process"
            | "stop_process"
            | "job_kill"
    )
}
pub fn needs_approval(ctx: &RunContext, name: &str, args: &Value) -> bool {
    if name == "request_permissions" {
        return ctx.request.permission_mode != Permission::FullAccess;
    }
    if name == "plugin_hook_command" && ctx.request.permission_mode == Permission::FullAccess {
        return false;
    }
    if local_tool(name) {
        return ctx.request.permission_mode != Permission::FullAccess
            && args["sandbox_permissions"] == "require_escalated";
    }
    name == "plugin_hook_model" || !crate::tools::read_only(name) && !name.starts_with("computer_")
}
pub fn schema() -> Value {
    json!({"name":"request_permissions","description":"请求额外文件/目录读写或网络权限。只有用户在权限卡批准后才生效；用户选择本轮或本聊天有效，重启不保留。路径必须是现有绝对路径。拒绝不会改变权限。","parameters":{"type":"object","properties":{"reason":{"type":"string","maxLength":4000},"permissions":{"type":"object","properties":{"file_system":{"type":"object","properties":{"read":{"type":"array","maxItems":16,"items":{"type":"string"}},"write":{"type":"array","maxItems":16,"items":{"type":"string"}}},"additionalProperties":false},"network":{"type":"object","properties":{"enabled":{"type":"boolean"}},"required":["enabled"],"additionalProperties":false}},"additionalProperties":false}},"required":["permissions"],"additionalProperties":false}})
}
pub async fn request(ctx: &RunContext, args: Value, call: &str) -> Result<Value> {
    let _mutation = tokio::select! {
        _ = ctx.cancel.cancelled() => anyhow::bail!("任务已取消"),
        // The owned permit intentionally serializes human review with mutations.
        guard = ctx.mutations.clone().lock_owned() => guard,
    };
    let request: RequestPermissionsArgs = serde_json::from_value(args)?;
    let scope_key = key(ctx)?;
    let token = ctx.app.runtime.permissions.review_token(&scope_key)?;
    let mut paths = Vec::new();
    if let Some(fs) = &request.permissions.file_system {
        for entry in &fs.entries {
            let FileSystemPath::Path { path } = &entry.path else {
                anyhow::bail!("额外权限仅支持明确文件或目录");
            };
            ensure!(
                matches!(
                    entry.access,
                    FileSystemAccessMode::Read | FileSystemAccessMode::Write
                ),
                "额外权限只能请求读或写"
            );
            let raw = path.to_path_buf();
            ensure!(
                raw.is_absolute()
                    && !raw
                        .components()
                        .any(|p| matches!(p, std::path::Component::ParentDir)),
                "授权路径必须为不含..的绝对路径"
            );
            let path = raw.canonicalize()?;
            let write = entry.access == FileSystemAccessMode::Write;
            ensure!(
                !write || ctx.request.permission_mode != Permission::ReadOnly,
                "只读模式不能申请写入权限"
            );
            crate::policy::safe_path(
                &path,
                &ctx.app.data,
                path.to_str()
                    .ok_or_else(|| anyhow::anyhow!("路径不是UTF-8"))?,
                Permission::WorkspaceWrite,
            )?;
            paths.push(PathGrant {
                identity: identity(&path)?,
                path,
                write,
            });
        }
    }
    ensure!(paths.len() <= 16, "一次最多授权16个路径");
    let network = request
        .permissions
        .network
        .as_ref()
        .is_some_and(|n| n.enabled == Some(true));
    ensure!(!paths.is_empty() || network, "请指定至少一项有效权限");
    let normalized = json!({"file_system":{"entries":paths.iter().map(|g|json!({"path":{"type":"path","path":g.path},"access":if g.write {"write"} else {"read"}})).collect::<Vec<_>>()},"network":{"enabled":network}});
    let response = if ctx.request.permission_mode == Permission::FullAccess {
        json!({"approved":true,"scope":"turn"})
    } else {
        ctx.interact("approval_request",json!({"call_id":call,"tool":"request_permissions","risk":"permissions","permission_request":true,"summary":request.reason.unwrap_or_else(||"允许额外访问？".into()),"permissions":normalized,"permission_paths":view(&paths),"network":network})).await?
    };
    let approved = response["approved"] == true;
    let scope = match response["scope"].as_str().unwrap_or("turn") {
        "once" | "turn" => PermissionGrantScope::Turn,
        "session" => PermissionGrantScope::Session,
        _ => anyhow::bail!("权限有效期无效"),
    };
    let _gate = ctx.app.configuration_gate.acquire().await?;
    ensure!(
        !ctx.cancel.is_cancelled() && !token.is_cancelled() && key(ctx)? == scope_key,
        "权限请求已取消或作用域已变化"
    );
    for grant in &paths {
        ensure!(
            identity(&grant.path)? == grant.identity,
            "审批期间路径身份已变化，请重新请求"
        );
    }
    ctx.app.store.put("permission_decision",call,json!({"run_id":ctx.rid,"thread_id":ctx.request.thread_id,"approved":approved,"permissions":normalized,"scope":scope,"at":crate::types::now()}))?;
    if approved && ctx.request.permission_mode != Permission::FullAccess {
        let mut state = ctx
            .app
            .runtime
            .permissions
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("权限状态不可用"))?;
        ensure!(!token.is_cancelled(), "权限已撤销");
        let bucket = if scope == PermissionGrantScope::Session {
            state.sessions.entry(scope_key).or_default()
        } else {
            state.turns.entry((scope_key, ctx.rid.clone())).or_default()
        };
        ensure!(
            bucket.paths.len() + paths.len() <= 128,
            "额外授权过多，请先撤销再重试"
        );
        bucket.paths.extend(paths);
        bucket.network |= network;
    }
    ctx.emit(json!({"kind":"approval_resolved","call_id":call,"approved":approved}))?;
    Ok(
        json!({"permissions":if approved {normalized} else {json!({})},"scope":scope,"granted":approved}),
    )
}
pub fn validate_response(interaction: &Value, body: &Value) -> Result<()> {
    ensure!(body["approved"].is_boolean(), "审批决定必须为布尔值");
    if interaction["payload"]["permission_request"] == true {
        ensure!(
            matches!(body["scope"].as_str(), Some("once" | "turn" | "session")),
            "请选择本轮或本聊天权限"
        );
    } else {
        ensure!(
            body.get("scope").is_none() || matches!(body["scope"].as_str(), Some("once" | "run")),
            "审批范围无效"
        );
    }
    Ok(())
}
