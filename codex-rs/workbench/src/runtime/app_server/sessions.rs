//! Native session identity/history belongs to app-server, product audit state to Store.
use super::{Startup, client::Rpc, protocol};
use crate::Workbench;
use anyhow::{Result, ensure};
use codex_app_server_protocol::{ClientRequest, RequestId, *};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(Serialize, Deserialize)]
pub(super) struct InspectBootstrap {
    home: PathBuf,
    root: PathBuf,
}

pub(super) async fn run_child(boot: InspectBootstrap, prepare: bool) -> Result<()> {
    ensure!(
        boot.home.is_absolute()
            && boot.home.is_dir()
            && !std::fs::symlink_metadata(&boot.home)?
                .file_type()
                .is_symlink(),
        "会话读取目录无效"
    );
    let model = crate::config::ModelSettings::default();
    let memory = crate::local_memory::EffectiveMemory {
        enabled: false,
        use_memories: false,
        generate_memories: false,
        version: crate::local_memory::MemoryVersion::V1,
        dedicated_tools: false,
        disable_on_external_context: true,
        dual_write: false,
    };
    let mut overrides = super::config::overrides(
        &model,
        &memory,
        &boot.home,
        "127.0.0.1:9",
        "session-read-only",
    );
    overrides.push((
        "approval_policy".into(),
        toml::Value::String("never".into()),
    ));
    overrides.push((
        "sandbox_mode".into(),
        toml::Value::String("read-only".into()),
    ));
    for name in ["goals", "multi_agent", "multi_agent_v2"] {
        overrides.push((format!("features.{name}"), toml::Value::Boolean(false)));
    }
    for name in ["remote_plugin", "recommended_plugins", "plugin_hooks"] {
        overrides.push((format!("features.{name}"), toml::Value::Boolean(false)));
    }
    let config = codex_core::config::ConfigBuilder::default()
        .loader_overrides(super::config::loader_overrides())
        .codex_home(boot.home.clone())
        .cli_overrides(overrides.clone())
        .harness_overrides(codex_core::config::ConfigOverrides {
            cwd: Some(boot.root),
            ..Default::default()
        })
        .build()
        .await?;
    let permissions = config.permissions.clone();

    codex_app_server::host_runtime::install(codex_app_server::host_runtime::HostRuntime {
        extensions: Arc::new(
            codex_extension_api::ExtensionRegistryBuilder::<codex_core::config::Config>::new()
                .build(),
        ),
        initialize_thread: Arc::new(move |options| {
            if !prepare {
                return Err(codex_protocol::error::CodexErr::InvalidRequest(
                    "会话读取连接禁止启动或恢复推理".into(),
                ));
            }
            options.config.permissions = permissions.clone();
            options
                .config
                .mcp_servers
                .set(HashMap::new())
                .map_err(|error| {
                    codex_protocol::error::CodexErr::InvalidRequest(error.to_string())
                })?;
            if !options.config.mcp_servers.is_empty() {
                return Err(codex_protocol::error::CodexErr::InvalidRequest(
                    "工作流准备连接不得加载 MCP 服务".into(),
                ));
            }
            options.config.memories.generate_memories = false;
            options.dynamic_tools.clear();
            options
                .thread_extension_init
                .insert(codex_extension_api::ToolPolicy {
                    allowed_tools: Some(Vec::new()),
                    expose_additional_permissions: false,
                    ..Default::default()
                });
            Ok(())
        }),
    })
    .map_err(anyhow::Error::msg)?;
    super::child::serve(overrides).await
}

pub(super) fn validate_new(home: &Path, thread: &Thread) -> Result<()> {
    codex_protocol::ThreadId::from_string(&thread.id)?;
    ensure!(!thread.ephemeral, "持久聊天不能绑定临时会话");
    let path = thread
        .path
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("官方会话缺少历史路径"))?;
    ensure!(
        path.is_absolute()
            && !path.components().any(|c| matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )),
        "官方会话历史路径无效"
    );
    let home = home.canonicalize()?;
    ensure!(
        path.starts_with(home.join("sessions")) || path.starts_with(home.join("archived_sessions")),
        "官方会话历史越出 NEXUS 隔离目录"
    );
    // Official legacy rollout creation is lazy until the first turn. Validate
    // existing ancestors without treating an uncreated history file as corrupt.
    let existing = path
        .ancestors()
        .find(|p| p.exists())
        .ok_or_else(|| anyhow::anyhow!("官方会话历史父目录不存在"))?;
    ensure!(
        existing.canonicalize()?.starts_with(&home),
        "官方会话历史父目录越界"
    );
    Ok(())
}

pub(super) fn validate(home: &Path, mapping: &Value, thread: &Thread) -> Result<()> {
    ensure!(
        mapping["id"].as_str() == Some(thread.id.as_str()),
        "官方会话标识与保存绑定不一致"
    );
    let saved = mapping["rollout"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("会话绑定缺少历史路径"))?;
    let path = thread
        .path
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("官方会话缺少持久历史路径"))?
        .canonicalize()?;
    let home = home.canonicalize()?;
    ensure!(
        path.starts_with(home.join("sessions")) || path.starts_with(home.join("archived_sessions")),
        "官方会话历史越出 NEXUS 隔离目录"
    );
    ensure!(
        Path::new(saved).canonicalize()? == path,
        "官方会话历史与保存绑定不一致"
    );
    ensure!(!thread.ephemeral, "持久聊天不能绑定临时会话");
    Ok(())
}

pub(super) async fn read_bound(rpc: &Rpc, home: &Path, mapping: &Value) -> Result<Thread> {
    let id = mapping["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("会话绑定缺少内核标识"))?;
    let response: ThreadReadResponse = rpc
        .call(ClientRequest::ThreadRead {
            request_id: RequestId::Integer(0),
            params: ThreadReadParams {
                thread_id: id.into(),
                include_turns: false,
            },
        })
        .await?;
    validate(home, mapping, &response.thread)?;
    Ok(response.thread)
}

pub(super) fn save(
    app: &Workbench,
    id: &str,
    thread: &Thread,
    run: Option<&str>,
    receipt: Option<Value>,
) -> Result<()> {
    let mut value = app.store.entity("kernel_session", id)?.unwrap_or(json!({}));
    value["source"] = json!("app-server");
    value["thread"] = serde_json::to_value(thread)?;
    value["observed_at"] = json!(crate::types::now());
    if let Some(run) = run {
        value["run_id"] = json!(run);
    }
    if let Some(receipt) = receipt {
        value["protocol"] = receipt;
    }
    app.store.put("kernel_session", id, value)
}

pub(crate) fn cached(app: &Workbench, id: &str) -> Result<Value> {
    Ok(app
        .store
        .entity("kernel_session", id)?
        .map(|mut value| {
            value["observation_only"] = json!(true);
            value
        })
        .unwrap_or(Value::Null))
}

pub(super) fn status(app: &Workbench, id: &str, status: Value) -> Result<()> {
    if let Some(mut value) = app.store.entity("kernel_session", id)? {
        value["thread"]["status"] = status;
        value["observed_at"] = json!(crate::types::now());
        app.store.put("kernel_session", id, value)?;
    }
    Ok(())
}

const INSPECT_POOL_IDLE_TTL: Duration = Duration::from_secs(45);

#[derive(PartialEq, Eq)]
struct PoolKey {
    executable: PathBuf,
    home: PathBuf,
    root: PathBuf,
}

struct PooledInspect {
    key: PoolKey,
    connection: Connection,
    last_used: std::time::Instant,
}

impl Drop for PooledInspect {
    fn drop(&mut self) {
        if let Some(mut child) = self.connection.child.take() {
            let _ = child.start_kill();
        }
        if let Some(drainer) = self.connection.drainer.take() {
            drainer.abort();
        }
    }
}

/// Runtime telemetry for [`InspectPool`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InspectPoolMetrics {
    pub hits: u64,
    pub misses: u64,
    pub invalidations: u64,
    pub warm: bool,
}

/// Reusable warm read-only `app-server` inspect process cache keyed by
/// `(executable, CODEX_HOME, workspace_root)`.
#[derive(Default)]
pub struct InspectPool {
    slot: std::sync::Mutex<Option<PooledInspect>>,
    hits: std::sync::atomic::AtomicU64,
    misses: std::sync::atomic::AtomicU64,
    invalidations: std::sync::atomic::AtomicU64,
}

impl InspectPool {
    fn take(&self, key: &PoolKey) -> Option<Connection> {
        let mut guard = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(mut entry) = guard.take() else {
            self.misses
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return None;
        };
        let alive = entry.key == *key
            && entry.last_used.elapsed() < INSPECT_POOL_IDLE_TTL
            && entry
                .connection
                .child
                .as_mut()
                .is_some_and(|child| child.try_wait().ok().flatten().is_none());
        if !alive {
            self.misses
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            drop(entry);
            return None;
        }
        self.hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        tracing::debug!("inspect_pool hit");
        if let Ok(mut notices) = entry.connection.notifications.lock() {
            notices.clear();
        }
        // Extract connection without killing the live child in `PooledInspect::drop`.
        let connection = Connection {
            notifications: entry.connection.notifications.clone(),
            rpc: entry.connection.rpc.clone(),
            child: entry.connection.child.take(),
            drainer: entry.connection.drainer.take(),
            receipt: entry.connection.receipt.take(),
            pool_key: entry.connection.pool_key.take(),
        };
        Some(connection)
    }

    fn put(&self, key: PoolKey, mut connection: Connection) {
        let alive = connection
            .child
            .as_mut()
            .is_some_and(|child| child.try_wait().ok().flatten().is_none());
        if !alive {
            return;
        }
        let mut guard = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(PooledInspect {
            key,
            connection,
            last_used: std::time::Instant::now(),
        });
    }

    pub fn invalidate(&self) {
        self.invalidations
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        tracing::debug!("inspect_pool invalidated");
        let mut guard = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.take();
    }

    pub fn metrics(&self) -> InspectPoolMetrics {
        let warm = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some();
        InspectPoolMetrics {
            hits: self.hits.load(std::sync::atomic::Ordering::Relaxed),
            misses: self.misses.load(std::sync::atomic::Ordering::Relaxed),
            invalidations: self
                .invalidations
                .load(std::sync::atomic::Ordering::Relaxed),
            warm,
        }
    }
}

pub(super) struct Connection {
    pub(super) notifications: Arc<std::sync::Mutex<Vec<Value>>>,
    pub(super) rpc: Arc<Rpc>,
    child: Option<tokio::process::Child>,
    drainer: Option<tokio::task::JoinHandle<()>>,
    pub(super) receipt: Option<Value>,
    pool_key: Option<PoolKey>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
        }
        if let Some(drainer) = &self.drainer {
            drainer.abort();
        }
    }
}
impl Connection {
    pub(super) async fn open(app: &Workbench, home: &Path, host: Option<&str>) -> Result<Self> {
        Self::connect(app, home, host, false, false).await
    }
    /// Open a read-only inspect connection backed by [`InspectPool`] when no
    /// active conversation control channel owns `host`.
    pub(super) async fn open_pooled(
        app: &Workbench,
        home: &Path,
        host: Option<&str>,
    ) -> Result<Self> {
        Self::connect(app, home, host, false, true).await
    }
    pub(super) async fn prepare(app: &Workbench, home: &Path) -> Result<Self> {
        Self::connect(app, home, None, true, false).await
    }
    async fn connect(
        app: &Workbench,
        home: &Path,
        host: Option<&str>,
        prepare: bool,
        pooled: bool,
    ) -> Result<Self> {
        if let Some(host) = host {
            let active: Vec<_> = app.runtime.active.lock().await.values().cloned().collect();
            for ctx in active {
                if ctx.request.thread_id == host {
                    let control = ctx.control.lock().await.clone();
                    if let Some(control) = control
                        && !control.root.lock().await.is_empty()
                    {
                        return Ok(Self {
                            notifications: Default::default(),
                            rpc: control.rpc.clone(),
                            child: None,
                            drainer: None,
                            receipt: None,
                            pool_key: None,
                        });
                    }
                    anyhow::bail!("会话正在初始化，请稍后读取内核状态");
                }
            }
        }
        let key = PoolKey {
            executable: app.app_server_executable.clone(),
            home: home.to_path_buf(),
            root: app.default_workspace.clone(),
        };
        if pooled
            && !prepare
            && let Some(mut cached) = app.runtime.inspect_pool.take(&key)
        {
            cached.pool_key = Some(key);
            return Ok(cached);
        }
        let child =
            super::command(&app.app_server_executable, home, &app.default_workspace)?.spawn()?;
        let (rpc, child, mut events) = Rpc::new(child)?;
        let mut connection = Self {
            notifications: Default::default(),
            rpc,
            child: Some(child),
            drainer: None,
            receipt: None,
            pool_key: (pooled && !prepare).then_some(key),
        };
        let result = async {
            let boot = InspectBootstrap { home: home.into(), root: app.default_workspace.clone() };
            let startup = if prepare { Startup::Prepare(boot) } else { Startup::Inspect(boot) };
            connection.rpc.send(serde_json::to_value(startup)?).await?;
            let ready = tokio::time::timeout(Duration::from_secs(20), events.recv()).await?.ok_or_else(|| anyhow::anyhow!("会话读取进程未就绪"))?;
            ensure!(ready["method"] == "workbench/ready", "会话读取进程启动失败");
            let rpc = connection.rpc.clone();
            let notifications=connection.notifications.clone();
            connection.drainer = Some(tokio::spawn(async move {
                while let Some(event) = events.recv().await {
                    if matches!(event["method"].as_str(),Some("mcpServer/oauthLogin/completed"|"workbench/transportClosed"|"thread/settings/updated")) {
                        let mut saved=notifications.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        if saved.len()>=16 {saved.remove(0);}
                        saved.push(event.clone());
                    }
                    if let Some(id) = event.get("id") { let _ = rpc.send(json!({"id":id,"error":{"code":-32601,"message":"会话读取连接不接受交互或工具请求"}})).await; }
                }
            }));
            connection.receipt = Some(protocol::initialize(&connection.rpc, home).await?);
            Ok::<_, anyhow::Error>(())
        }.await;
        if let Err(error) = result {
            let _ = connection.close().await;
            return Err(error);
        }
        Ok(connection)
    }
    pub(super) async fn close(&mut self) -> Result<()> {
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        self.rpc.close().await;
        let result = match tokio::time::timeout(Duration::from_secs(12), child.wait()).await {
            Ok(result) => {
                ensure!(result?.success(), "会话读取进程异常退出");
                Ok(())
            }
            Err(_) => {
                child.start_kill()?;
                child.wait().await?;
                anyhow::bail!("会话读取进程退出超时，已回收")
            }
        };
        if let Some(drainer) = self.drainer.take() {
            drainer.abort();
        }
        result
    }

    pub(super) async fn release(mut self, app: &Workbench, reusable: bool) -> Result<()> {
        if reusable
            && let Some(key) = self.pool_key.take()
            && self.child.is_some()
        {
            app.runtime.inspect_pool.put(key, self);
            return Ok(());
        }
        self.close().await
    }
}

pub(super) fn home(app: &Workbench) -> Result<PathBuf> {
    crate::local_memory::isolated_home(app, crate::local_memory::settings(app)?.version)
}

pub(super) async fn snapshot(app: &Workbench, mapping: &Value) -> Result<Value> {
    let _gate = app.runtime.session_queries.acquire().await?;
    let home = home(app)?;
    let connection = Connection::open_pooled(app, &home, None).await?;
    let result = async {
        let thread = read_bound(&connection.rpc, &home, mapping).await?;
        let mut cursor = None;
        let mut turns = Vec::new();
        let mut cursors = std::collections::HashSet::new();
        loop {
            let page: ThreadTurnsListResponse = connection
                .rpc
                .call(ClientRequest::ThreadTurnsList {
                    request_id: RequestId::Integer(0),
                    params: ThreadTurnsListParams {
                        thread_id: thread.id.clone(),
                        cursor,
                        limit: Some(100),
                        sort_direction: Some(SortDirection::Asc),
                        items_view: Some(TurnItemsView::NotLoaded),
                    },
                })
                .await?;
            turns.extend(
                page.data
                    .into_iter()
                    .map(|turn| json!({"id":turn.id,"status":turn.status})),
            );
            ensure!(turns.len() <= 10000, "会话超过工作流预览的10000回合边界");
            cursor = page.next_cursor;
            if let Some(next) = &cursor {
                ensure!(cursors.insert(next.clone()), "官方会话游标未前进");
            } else {
                break;
            }
        }
        Ok::<_, anyhow::Error>(json!({"thread":thread,"turns":turns}))
    }
    .await;
    let closed = connection.release(app, result.is_ok()).await;
    result.and_then(|value| {
        closed?;
        Ok(value)
    })
}

pub(crate) async fn read(
    app: &Workbench,
    id: &str,
    cursor: Option<String>,
    limit: u32,
) -> Result<Value> {
    ensure!((1..=100).contains(&limit), "会话历史分页大小必须为1–100");
    let _gate = app.runtime.session_queries.acquire().await?;
    app.store
        .entity("thread", id)?
        .ok_or_else(|| anyhow::anyhow!("会话不存在"))?;
    let Some(mapping) = app.store.entity("kernel_thread", id)? else {
        return Ok(
            json!({"source":"host-legacy","thread":null,"turns":[],"next_cursor":null,"bound":false}),
        );
    };
    let home = home(app)?;
    let connection = Connection::open_pooled(app, &home, Some(id)).await?;
    let result = async {
        let thread = read_bound(&connection.rpc, &home, &mapping).await?;
        let response: ThreadTurnsListResponse = connection.rpc.call(ClientRequest::ThreadTurnsList { request_id: RequestId::Integer(0), params: ThreadTurnsListParams { thread_id: thread.id.clone(), cursor, limit: Some(limit), sort_direction: Some(SortDirection::Desc), items_view: Some(TurnItemsView::Full) } }).await?;
        save(app, id, &thread, None, connection.receipt.clone())?;
        Ok::<_, anyhow::Error>(json!({"source":"app-server","bound":true,"thread":thread,"turns":response.data,"next_cursor":response.next_cursor,"prev_cursor":response.backwards_cursor,"host_thread_id":id}))
    }.await;
    let closed = connection.release(app, result.is_ok()).await;
    result.and_then(|value| {
        closed?;
        Ok(value)
    })
}

pub(crate) async fn list(
    app: &Workbench,
    cursor: Option<String>,
    limit: u32,
    archived: bool,
) -> Result<Value> {
    ensure!((1..=100).contains(&limit), "会话分页大小必须为1–100");
    let _gate = app.runtime.session_queries.acquire().await?;
    let host_ids: Vec<String> = app
        .store
        .entities("thread")?
        .into_iter()
        .filter_map(|thread| thread["id"].as_str().map(str::to_owned))
        .collect();
    let mappings = app.store.entities_by_ids("kernel_thread", &host_ids)?;
    let mut known = HashMap::new();
    for host in host_ids {
        if let Some(mapping) = mappings.get(&host) {
            ensure!(
                known
                    .insert(
                        mapping["id"].as_str().unwrap_or("").to_owned(),
                        (host, mapping.clone())
                    )
                    .is_none(),
                "多个工作台聊天绑定了同一内核会话"
            );
        }
    }
    if known.is_empty() {
        return Ok(json!({"source":"app-server","sessions":[],"next_cursor":null}));
    }
    let home = home(app)?;
    let connection = Connection::open_pooled(app, &home, None).await?;
    let result = async {
        let params = ThreadListParams {
            cursor,
            limit: Some(limit),
            excluded_thread_ids: None,
            sort_key: None,
            sort_direction: None,
            model_providers: Some(vec!["workbench".into()]),
            source_kinds: Some(vec![ThreadSourceKind::Custom, ThreadSourceKind::Exec]),
            originators: None,
            archived: Some(archived),
            section_id: None,
            project_id: None,
            cwd: None,
            // These are owned, already indexed mappings. Keep cursor precision
            // stable across the separate inspection process used for each page.
            use_state_db_only: true,
            search_term: None,
            parent_thread_id: None,
            ancestor_thread_id: None,
        };
        let response: ThreadListResponse = connection
            .rpc
            .call(ClientRequest::ThreadList {
                request_id: RequestId::Integer(0),
                params,
            })
            .await?;
        let mut sessions = Vec::new();
        for thread in response.data {
            if let Some((host, mapping)) = known.get(&thread.id) {
                validate(&home, mapping, &thread)?;
                sessions.push(json!({"host_thread_id":host,"thread":thread}));
            }
        }
        Ok::<_, anyhow::Error>(
            json!({"source":"app-server","sessions":sessions,"next_cursor":response.next_cursor}),
        )
    }
    .await;
    let closed = connection.release(app, result.is_ok()).await;
    result.and_then(|value| {
        closed?;
        Ok(value)
    })
}
