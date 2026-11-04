//! Reviewed, version-bound local environment lifecycle over owned host jobs.
use super::Scope;
use crate::{
    Workbench,
    policy::Progress,
    runtime::{Budget, RunContext},
    types::RunRequest,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::Mutex;

const RELATIVE: &str = ".codex/environments/environment.toml";
const LIMIT: usize = 64_000;
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlatformScript {
    pub script: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Script {
    pub script: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub darwin: Option<PlatformScript>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linux: Option<PlatformScript>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub win32: Option<PlatformScript>,
}
impl Script {
    pub(crate) fn effective(&self) -> &str {
        let value = match std::env::consts::OS {
            "macos" => &self.darwin,
            "windows" => &self.win32,
            _ => &self.linux,
        };
        value
            .as_ref()
            .map(|v| v.script.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.script)
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Action {
    pub name: String,
    pub command: String,
    pub icon: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
}
fn version() -> u32 {
    1
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    #[serde(default = "version")]
    pub version: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub setup: Script,
    #[serde(default)]
    pub cleanup: Script,
    #[serde(default)]
    pub actions: Vec<Action>,
}
impl Default for Environment {
    fn default() -> Self {
        Self {
            version: 1,
            name: "本地环境".into(),
            setup: Script::default(),
            cleanup: Script::default(),
            actions: Vec::new(),
        }
    }
}
fn platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        _ => "linux",
    }
}
fn valid_script(value: &str) -> bool {
    value.len() <= 8_000 && !value.contains('\0')
}
fn validate(env: &Environment) -> Result<()> {
    ensure!(
        env.version == 1 && !env.name.trim().is_empty() && env.name.len() <= 120,
        "环境版本或名称无效"
    );
    for scripts in [&env.setup, &env.cleanup] {
        ensure!(valid_script(&scripts.script), "脚本超过8000字节或包含NUL");
        for selected in [&scripts.darwin, &scripts.linux, &scripts.win32]
            .into_iter()
            .flatten()
        {
            ensure!(valid_script(&selected.script), "平台脚本无效");
        }
    }
    ensure!(env.actions.len() <= 20, "环境动作最多20项");
    let mut names = HashSet::new();
    for action in &env.actions {
        ensure!(
            !action.name.trim().is_empty()
                && action.name.len() <= 100
                && names.insert(action.name.clone()),
            "动作名称为空、重复或过长"
        );
        ensure!(
            !action.command.trim().is_empty() && valid_script(&action.command),
            "动作命令无效"
        );
        ensure!(
            matches!(action.icon.as_str(), "" | "tool" | "run" | "debug" | "test"),
            "动作图标无效"
        );
        ensure!(
            action
                .platform
                .as_deref()
                .is_none_or(|p| matches!(p, "darwin" | "linux" | "win32")),
            "动作平台无效"
        );
    }
    Ok(())
}
fn source(app: &Workbench, project: &str) -> Result<PathBuf> {
    let item = app
        .store
        .entity("project", project)?
        .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
    ensure!(item["projectless"] != true, "无项目聊天没有项目环境");
    Ok(super::project_roots::folders(app, &item)?[0].path.clone())
}
fn control_path(source: &Path) -> Result<PathBuf> {
    let mut current = source.to_path_buf();
    for name in [".codex", "environments", "environment.toml"] {
        current.push(name);
        if let Ok(meta) = std::fs::symlink_metadata(&current) {
            ensure!(!meta.is_symlink(), "环境配置路径不能包含链接");
        }
    }
    Ok(current)
}
fn raw(app: &Workbench, project: &str) -> Result<(Option<Vec<u8>>, String, PathBuf)> {
    let source = source(app, project)?;
    let path = control_path(&source)?;
    if !path.exists() {
        return Ok((None, "absent".into(), source));
    }
    let meta = std::fs::metadata(&path)?;
    ensure!(
        meta.is_file() && meta.len() <= LIMIT as u64,
        "环境配置不是有限普通文件"
    );
    let raw = std::fs::read(&path)?;
    ensure!(raw.len() <= LIMIT, "环境文件过大");
    let digest = crate::types::sha(&raw);
    Ok((Some(raw), digest, source))
}
pub fn read(app: &Workbench, project: &str) -> Result<(Environment, String, PathBuf)> {
    let (bytes, digest, source) = raw(app, project)?;
    let env: Environment = bytes
        .as_deref()
        .map(|raw| toml::from_str(std::str::from_utf8(raw)?).map_err(anyhow::Error::from))
        .transpose()?
        .unwrap_or_default();
    validate(&env)?;
    Ok((env, digest, source))
}
fn operation_view(app: &Workbench, mut item: Value) -> Result<Value> {
    if item["status"] == "executing" {
        if let Some(id) = item["job_id"].as_str() {
            if let Some(job) = app.store.entity("job", id)? {
                let status = if job["result"]["outcome_unknown"] == true
                    || matches!(job["status"].as_str(), Some("interrupted" | "cancelled"))
                {
                    "unknown"
                } else {
                    job["status"].as_str().unwrap_or("unknown")
                };
                item["status"] = json!(if status == "running" {
                    "executing"
                } else {
                    status
                });
                item["result"] = job["result"].clone();
            } else {
                item["status"] = json!("unknown");
            }
        } else {
            item["status"] = json!("unknown");
        }
    }
    Ok(item)
}
fn operations(app: &Workbench, project: &str) -> Result<Vec<Value>> {
    app.store
        .entities("environment_operation")?
        .into_iter()
        .filter(|v| v["project_id"] == project)
        .map(|v| operation_view(app, v))
        .collect()
}
fn settled(app: &Workbench, project: &str) -> Result<()> {
    ensure!(
        !operations(app, project)?
            .iter()
            .any(|v| matches!(v["status"].as_str(), Some("executing" | "unknown"))),
        "环境动作仍执行中或结果未知，请先核对回执"
    );
    Ok(())
}
pub fn ensure_ready(app: &Workbench, project: &str) -> Result<()> {
    settled(app, project)
}
fn snapshot(app: &Workbench, scope: &Scope) -> Result<Value> {
    let (env, digest, source) = match read(app, &scope.project) {
        Ok(value) => value,
        Err(error) => {
            let (bytes, digest, source) = raw(app, &scope.project)?;
            return Ok(
                json!({"root":scope.root,"source":source,"path":RELATIVE,"version":digest,"environment":Environment::default(),"platform":platform(),"actions":[],"setup":"","cleanup":"","parse_error":error.to_string(),"raw":bytes.map(|b|String::from_utf8_lossy(&b).into_owned()),"trusted_auto_initialize":false,"operations":operations(app,&scope.project)?}),
            );
        }
    };
    let trust = app
        .store
        .entity("environment_trust", &scope.project)?
        .unwrap_or(json!({}));
    let actions = env
        .actions
        .iter()
        .filter(|a| a.platform.as_deref().is_none_or(|p| p == platform()))
        .cloned()
        .collect::<Vec<_>>();
    Ok(
        json!({"root":scope.root,"source":source,"path":RELATIVE,"version":digest,"environment":env,"platform":platform(),"setup":env.setup.effective(),"cleanup":env.cleanup.effective(),"actions":actions,"trusted_auto_initialize":trust["digest"]==digest&&trust["source"]==json!(source)&&trust["automatic_setup"]==true,"operations":operations(app,&scope.project)?}),
    )
}
async fn context(app: Arc<Workbench>, scope: &Scope, source: &Path) -> Result<Arc<RunContext>> {
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"用户审核的本地环境动作","workspace_id":scope.project,"thread_id":if scope.thread.is_empty(){"environment-host"}else{&scope.thread},"permission_mode":"workspace-write","workspace":scope.root,"workspace_source":source}),
    )?;
    let model = app.model.lock().await.clone();
    let cancel = tokio_util::sync::CancellationToken::new();
    Ok(Arc::new(RunContext {
        #[cfg(feature = "app-server")]
        control: Mutex::new(None),
        app,
        rid: crate::types::id("environment"),
        agent_id: None,
        request,
        root: scope.root.clone(),
        cancel: cancel.clone(),
        run_cancel: cancel,
        started: std::time::Instant::now(),
        progress: Arc::new(Mutex::new(Progress::default())),
        observed: Arc::new(Mutex::new(HashMap::new())),
        mutations: Arc::new(Mutex::new(())),
        grants: Arc::new(Mutex::new(HashSet::new())),
        criteria: Arc::new(Mutex::new(Vec::new())),
        model,
        budget: Arc::new(std::sync::Mutex::new(Budget::default())),
        limit_reason: Arc::new(Mutex::new(None)),
        used_tokens: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        capabilities: json!({}),
    }))
}
struct Launch<'a> {
    source: &'a Path,
    digest: &'a str,
    kind: &'a str,
    name: &'a str,
    command: &'a str,
    id: &'a str,
}
async fn launch(app: Arc<Workbench>, scope: &Scope, request: Launch<'_>) -> Result<Value> {
    let Launch {
        source,
        digest,
        kind,
        name,
        command,
        id,
    } = request;
    ensure!(crate::types::valid_id(id), "动作请求标识无效");
    let fingerprint = crate::types::sha(
        json!([scope.project, scope.root, digest, kind, name, command])
            .to_string()
            .as_bytes(),
    );
    if let Some(item) = app.store.entity("environment_operation", id)? {
        ensure!(
            item["fingerprint"] == fingerprint,
            "相同动作请求标识的内容不同"
        );
        return operation_view(&app, item);
    }
    settled(&app, &scope.project)?;
    let roots = super::project_roots::scoped(&app, &scope.project, &scope.root)?;
    let jobs = app
        .runtime
        .jobs
        .lock()
        .await
        .values()
        .cloned()
        .collect::<Vec<_>>();
    for job in jobs {
        if roots
            .iter()
            .any(|f| super::paths_overlap(&f.path, &job.ctx.root))
        {
            ensure!(
                job.result.lock().await.is_some(),
                "项目仍有后台命令，请先停止后执行环境动作"
            );
        }
    }
    let mut item = json!({"id":id,"project_id":scope.project,"thread_id":scope.thread,"root":scope.root,"source":source,"version":digest,"kind":kind,"name":name,"command":command,"fingerprint":fingerprint,"status":"executing","created_at":crate::types::now()});
    app.store.put("environment_operation", id, item.clone())?;
    let ctx = context(app.clone(), scope, source).await?;
    // Workspace-write commands are argv-based; environment scripts explicitly
    // opt into the shell while retaining the same filesystem/network sandbox.
    let executable = format!("/bin/sh -c {}", shell_words::quote(command));
    match crate::processes::start(
        ctx,
        &json!({"command":executable,"timeout":if kind=="action"{1800}else{120}}),
    )
    .await
    {
        Ok(job) => {
            item["job_id"] = job["job_id"].clone();
            app.store.put("environment_operation", id, item.clone())?;
            Ok(item)
        }
        Err(error) => {
            item["status"] = json!("unknown");
            item["error"] = json!(error.to_string());
            app.store.put("environment_operation", id, item)?;
            Err(error)
        }
    }
}
pub async fn handle(
    app: Arc<Workbench>,
    scope: &Scope,
    method: &str,
    parts: &[&str],
    body: &Value,
) -> Result<Value> {
    if method == "GET" && parts.is_empty() {
        return snapshot(&app, scope);
    }
    if let ["operations", id] = parts {
        let item = app
            .store
            .entity("environment_operation", id)?
            .ok_or_else(|| anyhow::anyhow!("动作记录不存在"))?;
        ensure!(item["project_id"] == scope.project, "动作不属于项目");
        if method == "GET" {
            let mut view = operation_view(&app, item)?;
            if let Some(job) = view["job_id"]
                .as_str()
                .and_then(|id| app.runtime.jobs.try_lock().ok()?.get(id).cloned())
            {
                view["output"] = json!(
                    job.output
                        .lock()
                        .await
                        .chars()
                        .take(32_000)
                        .collect::<String>()
                );
            }
            return Ok(view);
        }
    }
    scope.writable(&app, body)?;
    ensure!(body["reviewed"] == true, "请核对环境脚本与执行影响");
    if method == "PUT" && parts.is_empty() {
        let (_, digest, source) = raw(&app, &scope.project)?;
        ensure!(body["version"] == digest, "环境配置已变化，请重新读取");
        settled(&app, &scope.project)?;
        let roots = super::project_roots::scoped(&app, &scope.project, &scope.root)?;
        super::ensure_idle_paths(
            &app,
            &roots.iter().map(|f| f.path.as_path()).collect::<Vec<_>>(),
        )
        .await?;
        let next: Environment = serde_json::from_value(body["environment"].clone())?;
        validate(&next)?;
        let bytes = toml::to_string_pretty(&next)?.into_bytes();
        ensure!(bytes.len() <= LIMIT, "环境文件过大");
        let path = control_path(&source)?;
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("环境路径无效"))?;
        std::fs::create_dir_all(parent)?;
        ensure!(
            parent.canonicalize()? == source.join(".codex/environments"),
            "环境目录被重定向"
        );
        ensure!(raw(&app, &scope.project)?.1 == digest, "环境在保存前变化");
        crate::config::atomic_write(&path, &bytes, false)?;
        app.store.put(
            "environment_trust",
            &scope.project,
            json!({"digest":crate::types::sha(&bytes),"automatic_setup":false}),
        )?;
        return snapshot(&app, scope);
    }
    if let ["operations", id, action] = parts {
        let mut item = app
            .store
            .entity("environment_operation", id)?
            .ok_or_else(|| anyhow::anyhow!("动作记录不存在"))?;
        ensure!(item["project_id"] == scope.project, "动作不属于项目");
        let view = operation_view(&app, item.clone())?;
        match (method, *action) {
            ("POST", "cancel") => {
                if let Some(job) = item["job_id"]
                    .as_str()
                    .and_then(|id| app.runtime.jobs.try_lock().ok()?.get(id).cloned())
                {
                    job.cancel.cancel();
                }
                Ok(view)
            }
            ("POST", "resolve") => {
                ensure!(
                    view["status"] == "unknown"
                        && body["note"]
                            .as_str()
                            .is_some_and(|n| !n.trim().is_empty() && n.len() <= 1000),
                    "请填写人工核对结果，运行中的动作不能解除"
                );
                item["status"] = json!("resolved");
                item["resolution"] = body["note"].clone();
                item["resolved_at"] = json!(crate::types::now());
                app.store.put("environment_operation", id, item.clone())?;
                Ok(item)
            }
            _ => anyhow::bail!("不支持的环境回执操作"),
        }
    } else {
        let (env, digest, source) = read(&app, &scope.project)?;
        ensure!(body["version"] == digest, "环境配置已变化，请重新读取");
        match (method, parts) {
            ("POST", ["trust"]) => {
                settled(&app, &scope.project)?;
                ensure!(digest != "absent", "请先保存环境");
                app.store.put("environment_trust",&scope.project,json!({"digest":digest,"source":source,"automatic_setup":body["automatic_setup"]==true,"reviewed_at":crate::types::now()}))?;
                snapshot(&app, scope)
            }
            ("POST", ["run"]) => {
                let kind = body["kind"].as_str().unwrap_or("");
                let name = body["name"].as_str().unwrap_or("");
                let command = match kind {
                    "setup" => env.setup.effective(),
                    "cleanup" => env.cleanup.effective(),
                    "action" => {
                        &env.actions
                            .iter()
                            .find(|a| {
                                a.name == name
                                    && a.platform.as_deref().is_none_or(|p| p == platform())
                            })
                            .ok_or_else(|| anyhow::anyhow!("动作不存在或不适用当前系统"))?
                            .command
                    }
                    _ => anyhow::bail!("动作类型无效"),
                };
                ensure!(!command.trim().is_empty(), "当前平台没有脚本");
                launch(
                    app.clone(),
                    scope,
                    Launch {
                        source: &source,
                        digest: &digest,
                        kind,
                        name,
                        command,
                        id: body["operation_id"].as_str().unwrap_or(""),
                    },
                )
                .await
            }
            _ => anyhow::bail!("环境入口不存在"),
        }
    }
}
/// Called only for a newly allocated worktree; trust binds exact source bytes.
pub async fn auto_initialize(
    app: Arc<Workbench>,
    project: &str,
    thread: &str,
    root: &Path,
) -> Result<()> {
    let (env, digest, source) = read(&app, project)?;
    let trust = app
        .store
        .entity("environment_trust", project)?
        .unwrap_or(json!({}));
    if trust["digest"] != digest
        || trust["source"] != json!(source)
        || trust["automatic_setup"] != true
        || env.setup.effective().trim().is_empty()
    {
        return Ok(());
    }
    let scope = Scope {
        project: project.into(),
        thread: thread.into(),
        root: root.to_path_buf(),
    };
    let id = format!(
        "env-auto-{}",
        crate::types::sha(
            json!([project, thread, root, digest])
                .to_string()
                .as_bytes()
        )
    );
    let item = launch(
        app.clone(),
        &scope,
        Launch {
            source: &source,
            digest: &digest,
            kind: "setup",
            name: "",
            command: env.setup.effective(),
            id: &id,
        },
    )
    .await?;
    if item["status"] == "resolved" {
        return Ok(());
    }
    let job_id = item["job_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("自动初始化回执未知，请核对环境动作"))?;
    let job = { app.runtime.jobs.lock().await.get(job_id).cloned() };
    if let Some(job) = job {
        let done = job.finished.notified();
        if job.result.lock().await.is_none() {
            tokio::time::timeout(std::time::Duration::from_secs(125), done).await?;
        }
    }
    let result = operation_view(
        &app,
        app.store
            .entity("environment_operation", &id)?
            .ok_or_else(|| anyhow::anyhow!("初始化回执缺失"))?,
    )?;
    ensure!(
        result["status"] == "completed",
        "自动初始化未成功；工作树和回执已保留，请核对环境动作后继续"
    );
    Ok(())
}
