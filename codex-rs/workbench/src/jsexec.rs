//! Official code-mode cells in an owned child process, with JSON store/load only.
//! This is not a Node runtime or an OS sandbox. Files/network are tool delegates.
#[cfg(feature = "js-runtime")]
use codex_workbench_sandbox::jsexec as trust;
#[cfg(not(feature = "js-runtime"))]
mod implementation {
    use crate::runtime::RunContext;
    use anyhow::Result;
    use serde_json::Value;
    use std::{path::PathBuf, sync::Arc};
    #[derive(Default)]
    pub struct Service;
    impl Service {
        pub fn with_host_program(_: PathBuf) -> Self {
            Self
        }
        pub fn available(&self) -> bool {
            false
        }
        pub fn status(&self) -> Value {
            serde_json::json!({"available":false,"reason":"此构建未启用JS client runtime"})
        }
        pub async fn shutdown(&self) {}
    }
    pub async fn run(_: Arc<RunContext>, _: Value, _: &str) -> Result<Value> {
        anyhow::bail!("本次构建未启用 js-runtime")
    }
}

#[cfg(feature = "js-runtime")]
mod implementation {
    use super::trust::TrustedHost;
    use crate::{runtime::RunContext, tools, workspace::Scope};
    use anyhow::{Result, ensure};
    use codex_code_mode::ProcessOwnedCodeModeSessionProvider;
    use codex_code_mode_protocol::{
        CellId, CodeModeNestedToolCall, CodeModeSession, CodeModeSessionCellExecutionLimits,
        CodeModeSessionDelegate, CodeModeSessionProvider, CodeModeToolKind, ExecuteRequest,
        FunctionCallOutputContentItem, NotificationFuture, RuntimeResponse, ToolDefinition,
        ToolInvocationFuture, WaitRequest,
    };
    use codex_protocol::ToolName;
    use serde_json::{Value, json};
    use std::{
        collections::{HashMap, HashSet},
        path::PathBuf,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        time::{Duration, Instant},
    };
    use tokio::sync::{Mutex, Notify};
    use tokio_util::sync::CancellationToken;

    const MAX_SESSIONS: usize = 32;
    const MAX_CALLS: usize = 64;
    struct State {
        provider: Option<ProcessOwnedCodeModeSessionProvider>,
        session: Option<Arc<dyn CodeModeSession>>,
        touched: Instant,
        blocked: bool,
    }
    impl Default for State {
        fn default() -> Self {
            Self {
                provider: None,
                session: None,
                touched: Instant::now(),
                blocked: false,
            }
        }
    }
    pub struct Service {
        host: PathBuf,
        trusted: Option<TrustedHost>,
        unavailable: String,
        protocol_failed: AtomicBool,
        entries: Mutex<HashMap<String, Arc<Mutex<State>>>>,
    }
    impl Default for Service {
        fn default() -> Self {
            Self::from_trust(TrustedHost::selected())
        }
    }
    impl Service {
        pub fn with_host_program(host: PathBuf) -> Self {
            Self::from_trust(TrustedHost::from_path(
                host,
                std::env::var("WORKBENCH_JS_HOST_SHA256").ok(),
            ))
        }
        pub fn with_trusted_host(host: PathBuf, digest: String) -> Self {
            Self::from_trust(TrustedHost::from_path(host, Some(digest)))
        }
        fn from_trust(result: Result<TrustedHost>) -> Self {
            let (host, trusted, unavailable) = match result {
                Ok(trusted) => (trusted.path.clone(), Some(trusted), String::new()),
                Err(error) => (PathBuf::new(), None, error.to_string()),
            };
            Self {
                host,
                trusted,
                unavailable,
                protocol_failed: AtomicBool::new(false),
                entries: Mutex::new(HashMap::new()),
            }
        }
        pub fn available(&self) -> bool {
            self.trusted.is_some() && !self.protocol_failed.load(Ordering::SeqCst)
        }
        pub fn status(&self) -> Value {
            json!({"available":self.available(),"kind":self.trusted.as_ref().map(|host|host.kind),"sha256":self.trusted.as_ref().map(|host|host.digest.as_str()),"limits":{"wall_deadline":true,"tool_calls":64,"output_bytes":64000,"heap_memory_hard_limit":false,"os_memory_limit":false},"bundled":self.trusted.as_ref().is_some_and(|host|host.kind=="selfbuilt-bundled"),"reason":if self.protocol_failed.load(Ordering::SeqCst){"JS宿主协议或制品验证失败，重启后端前已停用"}else{&self.unavailable}})
        }
        async fn entry(&self, key: &str) -> Result<Arc<Mutex<State>>> {
            let mut entries = self.entries.lock().await;
            entries.retain(|_, entry| {
                entry.try_lock().map_or(true, |state| {
                    state.blocked || state.touched.elapsed() < Duration::from_secs(1800)
                })
            });
            if let Some(entry) = entries.get(key) {
                return Ok(entry.clone());
            }
            ensure!(
                entries.len() < MAX_SESSIONS,
                "JS会话达到32个，请关闭空闲聊天或重启后重试"
            );
            let entry = Arc::new(Mutex::new(State::default()));
            entries.insert(key.into(), entry.clone());
            Ok(entry)
        }
        pub async fn shutdown(&self) {
            let entries = std::mem::take(&mut *self.entries.lock().await);
            for entry in entries.values() {
                let mut state = entry.clone().lock_owned().await;
                if let Some(session) = state.session.take() {
                    let _ = tokio::time::timeout(Duration::from_secs(2), session.shutdown()).await;
                }
                state.provider.take();
            }
        }
    }
    struct Delegate {
        ctx: Arc<RunContext>,
        parent: String,
        allowed: HashSet<String>,
        count: AtomicUsize,
        notifications: AtomicUsize,
        image_refs: Mutex<Vec<Value>>,
        pending: Arc<AtomicUsize>,
        settled: Arc<Notify>,
    }
    struct Pending(Arc<AtomicUsize>, Arc<Notify>);
    impl Drop for Pending {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
            self.1.notify_waiters();
        }
    }
    struct CancelOnDrop(CancellationToken);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.cancel();
        }
    }
    impl CodeModeSessionDelegate for Delegate {
        fn invoke_tool<'a>(
            &'a self,
            invocation: CodeModeNestedToolCall,
            cancel: CancellationToken,
        ) -> ToolInvocationFuture<'a> {
            Box::pin(async move {
                let name = invocation.tool_name.name.as_str();
                if !invocation.tool_name.is_default_namespace()
                    || !self.allowed.contains(name)
                    || matches!(name, "run_js" | "run_code" | "node_repl")
                {
                    return Err("JS调用不在本次工具目录".into());
                }
                if self.count.fetch_add(1, Ordering::SeqCst) >= MAX_CALLS {
                    return Err("每个JS单元最多64次工具调用".into());
                }
                if self.ctx.cancel.is_cancelled() || cancel.is_cancelled() {
                    return Err("任务已取消".into());
                }
                let nested_cancel = self.ctx.cancel.child_token();
                let _cancel_guard = CancelOnDrop(nested_cancel.clone());
                let tool_ctx = self
                    .ctx
                    .for_kernel_scope(self.ctx.agent_id.clone(), nested_cancel.clone());
                let call = format!(
                    "js-{}",
                    crate::types::sha(
                        format!("{}:{}", self.parent, invocation.runtime_tool_call_id).as_bytes()
                    )
                );
                let nested_name = name.to_owned();
                let parent = self.parent.clone();
                let nested_call = call.clone();
                self.pending.fetch_add(1, Ordering::SeqCst);
                let pending = Pending(self.pending.clone(), self.settled.clone());
                // Keep the dispatch ledger alive even when V8 drops its callback
                // future. Cancellation still reaches the shared run child token.
                let mut task = tokio::spawn(async move {
                    let _pending = pending;
                    tools::dispatch(
                        tool_ctx,
                        &nested_name,
                        invocation.input.unwrap_or_else(|| json!({})),
                        &nested_call,
                        Some(&parent),
                    )
                    .await
                });
                let result = tokio::select! {
                    result=&mut task=>result,
                    _=cancel.cancelled()=>{nested_cancel.cancel();task.await},
                }
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())?;
                let mut ids = Vec::new();
                fn collect(value: &Value, depth: usize, ids: &mut Vec<Value>) {
                    if depth > 12 || ids.len() >= 4 {
                        return;
                    }
                    match value {
                        Value::Object(object) => {
                            if let Some(id) = object.get("browser_image") {
                                ids.push(json!({"browser_image":id}));
                            }
                            for value in object.values() {
                                collect(value, depth + 1, ids)
                            }
                        }
                        Value::Array(array) => {
                            for value in array.iter().take(100) {
                                collect(value, depth + 1, ids)
                            }
                        }
                        _ => {}
                    }
                }
                collect(&result, 0, &mut ids);
                let mut saved = self.image_refs.lock().await;
                for id in ids {
                    if saved.len() < 4 && !saved.contains(&id) {
                        saved.push(id)
                    }
                }
                Ok(tools::model_projection(&self.ctx.rid, &call, &result))
            })
        }
        fn notify<'a>(
            &'a self,
            _call: String,
            _cell: CellId,
            text: String,
            cancel: CancellationToken,
        ) -> NotificationFuture<'a> {
            Box::pin(async move {
                if self.ctx.cancel.is_cancelled() || cancel.is_cancelled() {
                    return Err("任务已取消".into());
                }
                if self.notifications.fetch_add(1, Ordering::SeqCst) >= 100 {
                    return Err("JS通知超过100条".into());
                }
                let text = text.chars().take(8000).collect::<String>();
                self.ctx.emit(json!({"kind":"tool_output_delta","tool":"run_js","call_id":self.parent,"text":text})).map(|_|()).map_err(|error|error.to_string())
            })
        }
        fn cell_closed(&self, _cell: &CellId) {}
    }
    fn budget(ctx: &RunContext) -> Result<()> {
        ensure!(!ctx.cancel.is_cancelled(), "任务已取消");
        let budget = ctx
            .budget
            .lock()
            .map_err(|_| anyhow::anyhow!("运行预算不可用"))?;
        ensure!(
            budget
                .limit
                .is_none_or(|limit| budget.used.saturating_add(budget.reserved) < limit),
            "运行token预算已用尽"
        );
        ensure!(
            ctx.remaining_time()
                .is_none_or(|remaining| !remaining.is_zero()),
            "运行时间预算已用尽"
        );
        Ok(())
    }
    pub async fn run(ctx: Arc<RunContext>, args: Value, call: &str) -> Result<Value> {
        budget(&ctx)?;
        let code = args["code"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("code必须为字符串"))?;
        ensure!(code.len() <= 32000, "JS代码最多32000字节");
        let service = &ctx.app.runtime.js;
        ensure!(
            service.available(),
            "可信JS宿主不可用：{}",
            service.status()
        );
        let scope = Scope::resolve(&ctx.app, &ctx.request.workspace_id, &ctx.request.thread_id)?;
        ensure!(scope.root == ctx.root, "工作目录已变化");
        let key = crate::types::sha(
            format!(
                "{}:{}:{}:{}",
                scope.project,
                scope.thread,
                scope.root.display(),
                ctx.agent_id.as_deref().unwrap_or("")
            )
            .as_bytes(),
        );
        let entry = service.entry(&key).await?;
        let mut state = tokio::select! {_ = ctx.cancel.cancelled()=>anyhow::bail!("任务已取消"),_=ctx.time_limit_reached()=>anyhow::bail!("运行时间预算已用尽"),state=entry.lock_owned()=>state};
        ensure!(
            !state.blocked,
            "该JS会话的嵌套调用仍需核对证据，已阻止继续执行；请核对后重启宿主"
        );
        budget(&ctx)?;
        state.touched = Instant::now();
        let timeout = args["timeout_seconds"].as_u64().unwrap_or(30).clamp(1, 60);
        let timeout = Duration::from_secs(timeout);
        let deadline = tokio::time::Instant::now()
            + ctx
                .remaining_time()
                .map_or(timeout, |remaining| remaining.min(timeout));
        if args["reset"] == true {
            if let Some(session) = state.session.take() {
                let _ = tokio::time::timeout(Duration::from_secs(2), session.shutdown()).await;
            }
            state.provider.take();
        }
        if state.session.is_none() {
            if let Err(error) = service
                .trusted
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("JS宿主未配置"))?
                .recheck()
            {
                service.protocol_failed.store(true, Ordering::SeqCst);
                return Err(error);
            }
            let provider =
                ProcessOwnedCodeModeSessionProvider::with_host_program(service.host.clone());
            let session = tokio::select! {
                _=ctx.cancel.cancelled()=>anyhow::bail!("任务已取消"),
                result=tokio::time::timeout_at(deadline.min(tokio::time::Instant::now()+Duration::from_secs(10)),provider.create_session_with_limits(CodeModeSessionCellExecutionLimits{max_yield_time_ms:Some(1000),max_heap_size_bytes:None}))=>match result {Ok(Ok(session))=>session,Ok(Err(error))=>{let incompatible=error.starts_with("code-mode host rejected the handshake:") || error.starts_with("code-mode host returned an invalid handshake response:") || error.starts_with("code-mode host does not support session resource limits:") || error.contains("failed to decode code-mode IPC frame");if incompatible {service.protocol_failed.store(true,Ordering::SeqCst);anyhow::bail!("JS宿主V1/resource-limits协议不兼容，已停用：{error}")}anyhow::bail!("JS宿主启动/传输失败；已丢弃本次连接，下次单元重新校验：{error}")},Err(_)=>anyhow::bail!("JS宿主启动达到本次/根wall deadline；已回收，下次单元重新校验，未自动重放")},
            };
            state.provider = Some(provider);
            state.session = Some(session);
        }
        let session = state
            .session
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("JS会话不可用"))?
            .clone();
        let definitions = tools::catalog(&ctx)
            .await?
            .into_iter()
            .filter(|tool| {
                !matches!(
                    tool["name"].as_str(),
                    Some("run_js" | "run_code" | "node_repl")
                )
            })
            .map(|tool| {
                let name = tool["name"].as_str().unwrap_or("").to_owned();
                ToolDefinition {
                    name: name.clone(),
                    tool_name: ToolName::plain(name),
                    description: tool["description"].as_str().unwrap_or("").into(),
                    kind: CodeModeToolKind::Function,
                    input_schema: Some(tool["parameters"].clone()),
                    input_schema_max_bytes: Some(4000),
                    output_schema: None,
                }
            })
            .collect::<Vec<_>>();
        let cell_cancel = ctx.cancel.child_token();
        let delegate = Arc::new(Delegate {
            ctx: ctx.for_kernel_scope(ctx.agent_id.clone(), cell_cancel.clone()),
            parent: call.into(),
            allowed: definitions.iter().map(|tool| tool.name.clone()).collect(),
            count: AtomicUsize::new(0),
            notifications: AtomicUsize::new(0),
            image_refs: Mutex::new(Vec::new()),
            pending: Arc::new(AtomicUsize::new(0)),
            settled: Arc::new(Notify::new()),
        });
        let execute = async {
            let started = session
                .execute(
                    ExecuteRequest {
                        tool_call_id: call.into(),
                        enabled_tools: definitions,
                        source: code.into(),
                        yield_time_ms: Some(1000),
                        max_output_tokens: Some(4000),
                    },
                    delegate.clone(),
                    None,
                )
                .await
                .map_err(anyhow::Error::msg)?;
            let mut response = started
                .initial_response()
                .await
                .map_err(anyhow::Error::msg)?;
            let mut content = Vec::new();
            loop {
                let (items, cell, error, done) = match response {
                    RuntimeResponse::Yielded {
                        cell_id,
                        content_items,
                        ..
                    } => (content_items, cell_id, None, false),
                    RuntimeResponse::Result {
                        cell_id,
                        content_items,
                        error_text,
                        ..
                    } => (content_items, cell_id, error_text, true),
                    RuntimeResponse::Terminated {
                        cell_id,
                        content_items,
                        ..
                    } => (content_items, cell_id, Some("JS单元已终止".into()), true),
                };
                for item in items {
                    match item {
                        FunctionCallOutputContentItem::InputText{text}=>{content.push(json!({"type":"text","text":text}));},
                        _=>content.push(json!({"type":"text","text":"JS直接媒体输出未启用；请使用受控imagegen/browser_screenshot工具，结果会以真实图像附上。"})),
                    }
                }
                ensure!(
                    content.len() <= 100 && serde_json::to_vec(&content)?.len() <= 64000,
                    "JS输出超过64KB限制"
                );
                if done {
                    return Ok::<_, anyhow::Error>(
                        json!({"ok":error.is_none(),"error":error,"result":{"engine":"official-code-mode","limits":{"wall_deadline":true,"heap_memory_hard_limit":false,"os_memory_limit":false},"session_id":key,"content":content,"tool_images":delegate.image_refs.lock().await.clone(),"state":"仅store/load JSON在本聊天、当前工作目录和宿主生命周期内保留；不含Node模块、JS变量或opaque对象"}}),
                    );
                }
                budget(&ctx)?;
                response = session
                    .wait(
                        WaitRequest {
                            cell_id: cell,
                            yield_time_ms: 1000,
                        },
                        None,
                    )
                    .await
                    .map_err(anyhow::Error::msg)?
                    .into();
            }
        };
        let mut result = tokio::select! {
            result=execute=>result,
            _=ctx.cancel.cancelled()=>Err(anyhow::anyhow!("根任务已取消；JS会话回收，未自动重放")),
            _=tokio::time::sleep_until(deadline)=>Err(anyhow::anyhow!("JS达到本次/根运行wall deadline；会话回收，未自动重放")),
        };
        cell_cancel.cancel();
        if result.is_err() {
            // Shutdown cancels all callback tokens. Dropping this owned provider
            // ends only this scope's child process if shutdown cannot complete.
            state.session.take();
            let _ = tokio::time::timeout(Duration::from_secs(2), session.shutdown()).await;
            state.provider.take();
        }
        let settled = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let notified = delegate.settled.notified();
                if delegate.pending.load(Ordering::SeqCst) == 0 {
                    break;
                }
                notified.await;
            }
        })
        .await;
        if settled.is_err() {
            state.blocked = true;
            *ctx.limit_reason.lock().await =
                Some("JS嵌套调用未完成取消清理，已封锁会话并停止根运行；必须核对证据".into());
            ctx.run_cancel.cancel();
            state.session.take();
            let _ = tokio::time::timeout(Duration::from_secs(2), session.shutdown()).await;
            state.provider.take();
            for pending in ctx.app.store.calls(&ctx.rid)?.iter().filter(|pending| {
                pending["parent_call_id"] == call && pending["phase"] == "executing"
            }) {
                if let (Some(name), Some(id)) =
                    (pending["name"].as_str(), pending["call_id"].as_str())
                    && !tools::read_only(name)
                {
                    ctx.progress
                        .lock()
                        .await
                        .unknown
                        .insert(format!("{name}:{id}"));
                }
            }
            ctx.checkpoint().await?;
            return Ok(
                json!({"ok":false,"outcome_unknown":true,"error":"JS嵌套调用仍在取消清理，先读取调用证据；禁止自动重放"}),
            );
        }
        let unknown=ctx.app.store.calls(&ctx.rid)?.into_iter().filter(|nested|nested["parent_call_id"]==call && nested["result"]["outcome_unknown"]==true).map(|nested|json!({"tool":nested["name"],"call_id":nested["call_id"],"error":nested["result"]["error"]})).collect::<Vec<_>>();
        if !unknown.is_empty() {
            match result.as_mut() {
                Ok(output) => {
                    output["ok"] = json!(false);
                    output["outcome_unknown"] = json!(true);
                    output["nested_unknown"] = json!(unknown);
                }
                Err(_) => {
                    return Ok(
                        json!({"ok":false,"outcome_unknown":true,"error":result.err().map(|error|error.to_string()),"nested_unknown":unknown}),
                    );
                }
            }
        }
        state.touched = Instant::now();
        result
    }
}
pub use implementation::{Service, run};
