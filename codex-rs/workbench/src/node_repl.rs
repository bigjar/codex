//! Owned native Node REPL, fenced by an OS sandbox and immutable root-run authority.
//! Native objects persist between cells of one root run; never between root runs.
use crate::{runtime::RunContext, tools, workspace::Scope};
use anyhow::{Context, Result, ensure};
use codex_workbench_sandbox::node_repl as sandbox;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{ChildStdin, Command},
    sync::{Mutex, Notify, mpsc},
};
use tokio_util::sync::CancellationToken;
const WORKER: &str = include_str!("node_repl_worker.cjs");
const MAX_FRAME: usize = 256000;
const MAX_SESSIONS: usize = 32;
pub struct Service {
    program: Option<sandbox::Program>,
    reason: String,
    entries: Mutex<HashMap<String, Arc<Entry>>>,
}
struct Entry {
    rid: String,
    cancel: CancellationToken,
    state: Arc<Mutex<State>>,
}
#[derive(Default)]
struct State {
    worker: Option<Worker>,
    blocked: bool,
    receipts: HashMap<String, (String, Value)>,
}
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
struct Worker {
    input: Arc<Mutex<ChildStdin>>,
    events: mpsc::Receiver<Value>,
    stop: CancellationToken,
    active_until: Arc<AtomicU64>,
    epoch: Instant,
    generation: String,
    _scratch: Arc<Scratch>,
    stderr: Arc<Mutex<String>>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
impl Default for Service {
    fn default() -> Self {
        let configured = (|| {
            let path = std::env::var_os("WORKBENCH_NODE_REPL_NODE")
                .context("Node REPL未配置宿主；桌面会提供自己的Node/Electron")?;
            let digest = std::env::var("WORKBENCH_NODE_REPL_NODE_SHA256")
                .context("Node REPL宿主缺少operator核对的SHA256")?;
            sandbox::Program::verify(path.into(), digest)
        })();
        Self::from_program(configured)
    }
}
impl Service {
    fn from_program(result: Result<sandbox::Program>) -> Self {
        match result {
            Ok(program) => Self {
                program: Some(program),
                reason: String::new(),
                entries: Mutex::new(HashMap::new()),
            },
            Err(error) => Self {
                program: None,
                reason: error.to_string(),
                entries: Mutex::new(HashMap::new()),
            },
        }
    }
    pub fn with_trusted_program(path: PathBuf, digest: String) -> Self {
        Self::from_program(sandbox::Program::verify(path, digest))
    }
    pub fn available(&self) -> bool {
        self.program.is_some()
    }
    pub fn status(&self) -> Value {
        json!({"available":self.available(),"engine":"native-node-repl","sandbox":if cfg!(target_os="macos"){Some("macOS-seatbelt-deny-default")}else{None},"persistence":"native variables/functions/objects within one root run only; never cross-run heap reuse","host_sha256":self.program.as_ref().map(|p|p.sha256.as_str()),"worker_sha256":crate::types::sha(WORKER.as_bytes()),"reason":self.reason,"limits":{"wall_deadline":true,"root_budget":true,"tool_calls_per_cell":64,"output_bytes_per_cell":64000,"heap_memory_hard_limit":false,"os_memory_limit":false,"old_space_flag_mb":256,"scratch_file_limit_bytes":16777216,"scratch_monitored_bytes":64000000,"idle_seconds":300}})
    }
    pub async fn shutdown_run(&self, rid: &str) {
        let entries = {
            let mut entries = self.entries.lock().await;
            entries
                .extract_if(|_, entry| entry.rid == rid)
                .map(|(_, entry)| entry)
                .collect::<Vec<_>>()
        };
        for entry in entries {
            entry.cancel.cancel();
            entry.state.lock().await.worker.take();
        }
    }
    pub async fn shutdown(&self) {
        let entries = self
            .entries
            .lock()
            .await
            .drain()
            .map(|(_, e)| e)
            .collect::<Vec<_>>();
        for entry in entries {
            entry.cancel.cancel();
            entry.state.lock().await.worker.take();
        }
    }
    async fn entry(&self, key: &str, rid: &str) -> Result<Arc<Entry>> {
        let mut entries = self.entries.lock().await;
        if let Some(entry) = entries.get(key) {
            return Ok(entry.clone());
        }
        ensure!(
            entries.len() < MAX_SESSIONS,
            "Node活跃运行会话达到32个；等待已有运行结束"
        );
        let entry = Arc::new(Entry {
            rid: rid.into(),
            cancel: CancellationToken::new(),
            state: Arc::new(Mutex::new(State::default())),
        });
        entries.insert(key.into(), entry.clone());
        Ok(entry)
    }
}
async fn write(input: &Arc<Mutex<ChildStdin>>, value: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(
        bytes.len() <= MAX_FRAME,
        "Node IPC消息超过256KB；请分页读取工具证据"
    );
    // Own the writer lease across awaits so a frame cannot interleave with another sender.
    let mut writer = input.clone().lock_owned().await;
    writer.write_u32_le(u32::try_from(bytes.len())?).await?;
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}
// Every directory remains pinned by an fd. A model-controlled rename/symlink
// swap must never turn a host quota walk into a read of the user's filesystem.
#[cfg(target_os = "macos")]
fn scratch_size(path: &std::path::Path) -> Result<()> {
    scratch_size_walk(path, |_, _| {})
}
#[cfg(target_os = "macos")]
fn scratch_size_walk(
    path: &std::path::Path,
    mut before_open: impl FnMut(libc::c_int, &std::ffi::CStr),
) -> Result<()> {
    use std::ffi::CStr;
    use std::os::fd::{FromRawFd, IntoRawFd};
    use std::os::unix::fs::OpenOptionsExt;
    struct Directory(*mut libc::DIR);
    impl Drop for Directory {
        fn drop(&mut self) {
            // SAFETY: fdopendir transferred this unique stream to Directory.
            unsafe {
                libc::closedir(self.0);
            }
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC);
    let mut directories = vec![options.open(path)?];
    let mut count = 0u64;
    let mut bytes = 0u64;
    while let Some(directory) = directories.pop() {
        let fd = directory.into_raw_fd();
        // SAFETY: fd is uniquely owned and references an opened directory.
        let stream = unsafe { libc::fdopendir(fd) };
        if stream.is_null() {
            let error = std::io::Error::last_os_error();
            // SAFETY: fdopendir failed and therefore did not consume fd.
            unsafe {
                libc::close(fd);
            }
            return Err(error.into());
        }
        let stream = Directory(stream);
        // SAFETY: stream remains live and uniquely owned through this loop.
        let parent = unsafe { libc::dirfd(stream.0) };
        loop {
            // SAFETY: thread-local errno pointer and stream are valid here.
            unsafe {
                *libc::__error() = 0;
            }
            // SAFETY: no other thread accesses this owned DIR stream.
            let item = unsafe { libc::readdir(stream.0) };
            if item.is_null() {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error().unwrap_or(0) != 0 {
                    return Err(error.into());
                }
                break;
            }
            // SAFETY: readdir returned a NUL-terminated name, copied before
            // the next readdir call can reuse its storage.
            let name = unsafe { CStr::from_ptr((*item).d_name.as_ptr()) }.to_owned();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            count += 1;
            ensure!(count <= 2048, "Node scratch文件数量超过2048");
            // SAFETY: zeroed stat is initialized by successful fstatat.
            let mut metadata: libc::stat = unsafe { std::mem::zeroed() };
            // SAFETY: parent is pinned; name is one directory-entry component.
            if unsafe {
                libc::fstatat(
                    parent,
                    name.as_ptr(),
                    &mut metadata,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } != 0
            {
                let error = std::io::Error::last_os_error();
                if error.kind() == std::io::ErrorKind::NotFound {
                    continue;
                }
                return Err(error.into());
            }
            match metadata.st_mode & libc::S_IFMT {
                libc::S_IFDIR => {
                    before_open(parent, &name);
                    // SAFETY: open relative to pinned parent, refusing symlinks
                    // atomically even when the entry changed after fstatat.
                    let child = unsafe {
                        libc::openat(
                            parent,
                            name.as_ptr(),
                            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                        )
                    };
                    if child < 0 {
                        let error = std::io::Error::last_os_error();
                        if matches!(
                            error.raw_os_error(),
                            Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP)
                        ) {
                            continue;
                        }
                        return Err(error.into());
                    }
                    // SAFETY: successful openat transferred one new owned fd.
                    directories.push(unsafe { std::fs::File::from_raw_fd(child) });
                }
                libc::S_IFREG => {
                    bytes = bytes.saturating_add(u64::try_from(metadata.st_size).unwrap_or(0));
                    ensure!(bytes <= 64000000, "Node scratch超过64MB监测上限");
                }
                _ => {}
            }
        }
    }
    Ok(())
}
#[cfg(not(target_os = "macos"))]
fn scratch_size(_: &std::path::Path) -> Result<()> {
    anyhow::bail!("此平台没有已验证的Node scratch监管")
}

impl Worker {
    async fn start(
        program: &sandbox::Program,
        key: &str,
        ctx: &RunContext,
        entry_cancel: CancellationToken,
    ) -> Result<Self> {
        program.recheck()?;
        let directory =
            PathBuf::from("/private/tmp").join(format!("workbench-node-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;
        }
        let scratch = Arc::new(Scratch(directory.canonicalize()?));
        let worker = scratch.0.join("worker.cjs");
        std::fs::write(&worker, WORKER)?;
        let profile = scratch.0.join("profile.sb");
        std::fs::write(&profile, sandbox::profile(program, &scratch.0)?)?;
        let mut command = Command::new("/usr/bin/sandbox-exec");
        command
            .args(["-f"])
            .arg(profile)
            .arg(&program.path)
            .args(["--no-addons", "--permission", "--max-old-space-size=256"])
            .arg(format!("--allow-fs-read={}", program.root.display()))
            .arg(format!("--allow-fs-read={}", scratch.0.display()))
            .arg(format!("--allow-fs-write={}", scratch.0.display()))
            .arg(worker)
            .current_dir(&scratch.0)
            .env_clear()
            .env("ELECTRON_RUN_AS_NODE", "1")
            .env("HOME", &scratch.0)
            .env("TMPDIR", &scratch.0)
            .env("PATH", "/usr/bin:/bin")
            .env("WORKBENCH_NODE_REPL_SCOPE", key)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        {
            command.process_group(0);
            unsafe {
                command.pre_exec(|| {
                    let file = libc::rlimit {
                        rlim_cur: 16777216,
                        rlim_max: 16777216,
                    };
                    if libc::setrlimit(libc::RLIMIT_FSIZE, &file) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    let core = libc::rlimit {
                        rlim_cur: 0,
                        rlim_max: 0,
                    };
                    if libc::setrlimit(libc::RLIMIT_CORE, &core) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let mut child = command
            .spawn()
            .context("无法启动受沙箱约束的Node；不会无沙箱重试")?;
        let input = Arc::new(Mutex::new(child.stdin.take().context("Node stdin缺失")?));
        let mut output = child.stdout.take().context("Node stdout缺失")?;
        let mut errors = child.stderr.take().context("Node stderr缺失")?;
        let stop = CancellationToken::new();
        let epoch = Instant::now();
        let last = Arc::new(AtomicU64::new(0));
        let active_until = Arc::new(AtomicU64::new(0));
        let stderr = Arc::new(Mutex::new(String::new()));
        let (sender, events) = mpsc::channel(256);
        let reader_stop = stop.clone();
        let reader_last = last.clone();
        tokio::spawn(async move {
            loop {
                let result = async {
                    let count = usize::try_from(output.read_u32_le().await?)?;
                    ensure!(count <= MAX_FRAME, "Node stdout帧超过256KB");
                    let mut bytes = vec![0; count];
                    output.read_exact(&mut bytes).await?;
                    Ok::<Value, anyhow::Error>(serde_json::from_slice(&bytes)?)
                }
                .await;
                match result {
                    Ok(value) => {
                        reader_last.store(
                            u64::try_from(epoch.elapsed().as_millis()).unwrap_or(u64::MAX),
                            Ordering::SeqCst,
                        );
                        if value["type"] != "heartbeat" && sender.try_send(value).is_err() {
                            reader_stop.cancel();
                            break;
                        }
                    }
                    Err(error) => {
                        let _=sender.try_send(json!({"type":"fatal","error":format!("Node IPC已断开或无效：{error}")}));
                        reader_stop.cancel();
                        break;
                    }
                }
            }
        });
        let error_stop = stop.clone();
        let error_text = stderr.clone();
        tokio::spawn(async move {
            let mut bytes = [0; 2048];
            loop {
                match errors.read(&mut bytes).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut text = error_text.lock().await;
                        if text.len() + n > 12000 {
                            error_stop.cancel();
                            break;
                        }
                        text.push_str(&String::from_utf8_lossy(&bytes[..n]));
                    }
                }
            }
        });
        let monitor_stop = stop.clone();
        let monitor_until = active_until.clone();
        let monitor_scratch = scratch.clone();
        let root = ctx.run_cancel.clone();
        let owner = ctx.cancel.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(500));
            let mut last_cell = Instant::now();
            let mut ticks = 0u32;
            loop {
                tokio::select! {_=monitor_stop.cancelled()=>break,_=entry_cancel.cancelled()=>break,_=root.cancelled()=>break,_=owner.cancelled()=>break,_=interval.tick()=>{let now=u64::try_from(epoch.elapsed().as_millis()).unwrap_or(u64::MAX);let until=monitor_until.load(Ordering::SeqCst);if until>0{last_cell=Instant::now();if now>until{break}}else if now.saturating_sub(last.load(Ordering::SeqCst))>3000 || last_cell.elapsed()>Duration::from_secs(300){break}ticks=ticks.wrapping_add(1);if ticks.is_multiple_of(2) && scratch_size(&monitor_scratch.0).is_err(){break}}}
            }
            monitor_stop.cancel();
            let _ = child.start_kill();
            let _ = child.wait().await;
            drop(monitor_scratch);
        });
        Ok(Self {
            input,
            events,
            stop,
            active_until,
            epoch,
            generation: uuid::Uuid::new_v4().to_string(),
            _scratch: scratch,
            stderr,
        })
    }
    async fn event(&mut self) -> Result<Value> {
        tokio::select! {biased; value=self.events.recv()=>value.context("Node事件流已关闭"),_=self.stop.cancelled()=>anyhow::bail!("Node进程已回收：{}",self.stderr.lock().await.chars().take(2000).collect::<String>())}
    }
}
struct Pending(Arc<AtomicUsize>, Arc<Notify>);
impl Drop for Pending {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
        self.1.notify_waiters();
    }
}
fn collect_images(value: &Value, depth: usize, images: &mut Vec<Value>) {
    if depth > 12 || images.len() >= 4 {
        return;
    }
    match value {
        Value::Object(object) => {
            if let Some(id) = object.get("browser_image") {
                let image = json!({"browser_image":id});
                if !images.contains(&image) {
                    images.push(image)
                }
            }
            for item in object.values() {
                collect_images(item, depth + 1, images)
            }
        }
        Value::Array(array) => {
            for item in array.iter().take(100) {
                collect_images(item, depth + 1, images)
            }
        }
        _ => {}
    }
}
pub fn worker_sha256() -> String {
    crate::types::sha(WORKER.as_bytes())
}
fn budget(ctx: &RunContext) -> Result<()> {
    ensure!(!ctx.cancel.is_cancelled(), "根任务已取消");
    let budget = ctx
        .budget
        .lock()
        .map_err(|_| anyhow::anyhow!("预算不可用"))?;
    ensure!(
        budget
            .limit
            .is_none_or(|limit| budget.used.saturating_add(budget.reserved) < limit),
        "根token预算已用尽"
    );
    ensure!(
        ctx.remaining_time()
            .is_none_or(|remaining| !remaining.is_zero()),
        "根wall预算已用尽"
    );
    Ok(())
}
pub async fn run(ctx: Arc<RunContext>, args: Value, call: &str) -> Result<Value> {
    budget(&ctx)?;
    let service = &ctx.app.runtime.node_repl;
    ensure!(service.available(), "Node REPL不可用：{}", service.status());
    let scope = Scope::resolve(&ctx.app, &ctx.request.workspace_id, &ctx.request.thread_id)?;
    ensure!(scope.root == ctx.root, "工作目录已改变");
    let key = format!(
        "{}:{}",
        ctx.rid,
        crate::types::sha(
            format!(
                "{}:{}:{}:{}",
                scope.project,
                scope.thread,
                scope.root.display(),
                ctx.agent_id.as_deref().unwrap_or("root")
            )
            .as_bytes()
        )
    );
    let entry = service.entry(&key, &ctx.rid).await?;
    let mut state = tokio::select! {_=ctx.cancel.cancelled()=>anyhow::bail!("任务取消"),_=ctx.time_limit_reached()=>anyhow::bail!("根wall预算已用尽"),state=entry.state.clone().lock_owned()=>state};
    ensure!(
        !state.blocked,
        "Node嵌套效果尚未核对，根运行已停止；禁止重放"
    );
    let code = args["code"].as_str().context("code须为字符串")?;
    ensure!(code.len() <= 32000, "Node代码超过32000字节");
    let fingerprint = crate::types::sha(serde_json::to_vec(&args)?.as_slice());
    if let Some((prior, result)) = state.receipts.get(call) {
        ensure!(*prior == fingerprint, "相同call ID不能更改Node代码");
        return Ok(result.clone());
    }
    ensure!(state.receipts.len() < 64, "每根运行最多64个Node单元");
    let seconds = args["timeout_seconds"].as_u64().unwrap_or(30).clamp(1, 60);
    let timeout = Duration::from_secs(seconds);
    let deadline = tokio::time::Instant::now()
        + ctx
            .remaining_time()
            .map_or(timeout, |remaining| remaining.min(timeout));
    if args["reset"] == true || state.worker.as_ref().is_some_and(|w| w.stop.is_cancelled()) {
        state.worker.take();
    }
    let started = async {
        if state.worker.is_none() {
            state.worker = Some(
                Worker::start(
                    service.program.as_ref().context("Node宿主缺失")?,
                    &key,
                    &ctx,
                    entry.cancel.clone(),
                )
                .await?,
            );
            let ready = state.worker.as_mut().context("worker缺失")?.event().await?;
            ensure!(
                ready["type"] == "ready"
                    && ready["protocol"] == 1
                    && ready["permissions"] == true
                    && ready["scope"] == key,
                "Node权限/协议/作用域握手不匹配；拒绝降级"
            );
        }
        Ok::<_, anyhow::Error>(())
    };
    let startup = tokio::select! {_=ctx.cancel.cancelled()=>Err(anyhow::anyhow!("根任务取消")),_=tokio::time::sleep_until(deadline)=>Err(anyhow::anyhow!("Node启动达到wall截止；未执行或重发代码")),result=started=>result};
    if let Err(error) = startup {
        state.worker.take();
        let output = json!({"ok":false,"outcome_unknown":false,"error":error.to_string()});
        state
            .receipts
            .insert(call.into(), (fingerprint, output.clone()));
        return Ok(output);
    }
    let worker = state.worker.as_mut().context("Node worker缺失")?;
    worker.active_until.store(
        u64::try_from(
            (worker.epoch.elapsed()
                + deadline.saturating_duration_since(tokio::time::Instant::now()))
            .as_millis(),
        )
        .unwrap_or(u64::MAX),
        Ordering::SeqCst,
    );
    let generation = worker.generation.clone();
    let cell = uuid::Uuid::new_v4().to_string();
    let input = worker.input.clone();
    let cell_cancel = ctx.cancel.child_token();
    let pending = Arc::new(AtomicUsize::new(0));
    let settled = Arc::new(Notify::new());
    let images = Arc::new(Mutex::new(Vec::new()));
    let active = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let allowed = tools::catalog(&ctx)
        .await?
        .into_iter()
        .filter_map(|v| v["name"].as_str().map(str::to_owned))
        .filter(|name| !matches!(name.as_str(), "node_repl" | "run_js" | "run_code"))
        .collect::<HashSet<_>>();
    let nested_serial = Arc::new(Mutex::new(()));
    let mut requests = HashSet::new();
    let mut content = Vec::new();
    let mut output_bytes = 0usize;
    let execute = async {
        write(&input, &json!({"type":"execute","cell":cell,"code":code})).await?;
        loop {
            budget(&ctx)?;
            let event = worker.event().await?;
            ensure!(
                event["cell"] == cell || event["type"] == "fatal",
                "Node跨cell或伪造的IPC帧；会话回收"
            );
            match event["type"].as_str() {
                Some("fatal") => anyhow::bail!("Node宿主失败：{}", event["error"]),
                Some("output") => {
                    let text = event["text"].as_str().context("Node输出无效")?;
                    output_bytes = output_bytes.saturating_add(text.len());
                    ensure!(
                        output_bytes <= 64000 && content.len() < 100,
                        "Node输出超过64KB/100项"
                    );
                    content.push(json!({"type":"text","text":text}));
                    ctx.emit(json!({"kind":"tool_output_delta","tool":"node_repl","call_id":call,"text":text}))?;
                }
                Some("tool") => {
                    let name = event["name"].as_str().context("Node工具名缺失")?.to_owned();
                    let id = event["id"].as_u64().context("Node工具请求ID无效")?;
                    ensure!(
                        requests.len() < 64 && requests.insert(id),
                        "Node工具请求重复或超过64次"
                    );
                    ensure!(
                        allowed.contains(&name),
                        "Node工具不在本轮目录，禁止递归/跨作用域调用"
                    );
                    let tool_ctx = ctx.for_kernel_scope(ctx.agent_id.clone(), cell_cancel.clone());
                    let nested_call = format!(
                        "node-{}",
                        crate::types::sha(format!("{call}:{cell}:{id}").as_bytes())
                    );
                    let args = event["args"].clone();
                    let parent = call.to_owned();
                    let writer = input.clone();
                    let request_cell = cell.clone();
                    let pending_count = pending.clone();
                    let pending_settled = settled.clone();
                    let request_active = active.clone();
                    let request_images = images.clone();
                    let request_serial = nested_serial.clone();
                    pending_count.fetch_add(1, Ordering::SeqCst);
                    tokio::spawn(async move {
                        let _pending = Pending(pending_count, pending_settled);
                        // A delegated effect owns its serial lease until its ledger receipt settles.
                        let _serial = request_serial.lock_owned().await;
                        let root_cancel = tool_ctx.run_cancel.clone();
                        let run_id = tool_ctx.rid.clone();
                        let unknown_gate = !tools::read_only(&name)
                            && name != "resolve_interrupted_call"
                            && !tool_ctx.progress.lock().await.unknown.is_empty();
                        let result = if unknown_gate {
                            Err(anyhow::anyhow!(
                                "根运行存在未核对效果；Node拒绝新修改，不自动重放"
                            ))
                        } else {
                            tools::dispatch(tool_ctx, &name, args, &nested_call, Some(&parent))
                                .await
                        };
                        if result
                            .as_ref()
                            .is_ok_and(|value| value["outcome_unknown"] == true)
                        {
                            root_cancel.cancel();
                        }
                        let response = match result {
                            Ok(result) => {
                                collect_images(&result, 0, &mut *request_images.lock().await);
                                let result = if result.to_string().len() > 200000 {
                                    tools::model_projection(&run_id, &nested_call, &result)
                                } else {
                                    result
                                };
                                json!({"type":"tool_result","cell":request_cell,"id":id,"result":result})
                            }
                            Err(error) => {
                                json!({"type":"tool_result","cell":request_cell,"id":id,"error":error.to_string()})
                            }
                        };
                        if request_active.load(Ordering::SeqCst) {
                            let _ = tokio::time::timeout(
                                Duration::from_secs(2),
                                write(&writer, &response),
                            )
                            .await;
                        }
                    });
                }
                Some("done") => {
                    if let Some(value) = event["value"]
                        .as_str()
                        .filter(|value| *value != "undefined")
                    {
                        output_bytes = output_bytes.saturating_add(value.len());
                        ensure!(output_bytes <= 64000, "Node输出超过64KB");
                        content.push(json!({"type":"text","text":value}));
                    }
                    return Ok::<_, anyhow::Error>(
                        json!({"ok":event["error"].is_null(),"error":event["error"],"result":{"engine":"native-node-repl","session_id":key,"generation":generation,"persistence":"root-run-only","content":content,"limits":{"heap_memory_hard_limit":false,"os_memory_limit":false}}}),
                    );
                }
                _ => anyhow::bail!("无效Node事件"),
            }
        }
    };
    let outcome = tokio::select! {_=ctx.cancel.cancelled()=>Err(anyhow::anyhow!("根任务取消；Node回收，未重发")),_=tokio::time::sleep_until(deadline)=>Err(anyhow::anyhow!("Node达到本次/根wall截止；进程回收，未自动重放")),result=execute=>result};
    active.store(false, Ordering::SeqCst);
    cell_cancel.cancel();
    let failed = outcome.is_err();
    if let Some(worker) = state.worker.as_ref() {
        worker.active_until.store(0, Ordering::SeqCst);
    }
    if failed {
        state.worker.take();
    }
    let drain = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let notified = settled.notified();
            if pending.load(Ordering::SeqCst) == 0 {
                break;
            }
            notified.await;
        }
    })
    .await;
    let calls = ctx.app.store.calls(&ctx.rid)?;
    let unknown = calls
        .iter()
        .filter(|nested| {
            nested["parent_call_id"] == call
                && (nested["result"]["outcome_unknown"] == true
                    || drain.is_err()
                        && nested["phase"] == "executing"
                        && nested["name"]
                            .as_str()
                            .is_some_and(|name| !tools::read_only(name)))
        })
        .map(|call| json!({"tool":call["name"],"call_id":call["call_id"]}))
        .collect::<Vec<_>>();
    let mut result = outcome.unwrap_or_else(
        |error| json!({"ok":false,"error":error.to_string(),"outcome_unknown":false}),
    );
    if drain.is_err() {
        state.blocked = true;
        state.worker.take();
        ctx.run_cancel.cancel();
        result["ok"] = json!(false);
        result["outcome_unknown"] = json!(true);
        result["error"] = json!("Node嵌套调用尚未完成取消记账；根运行已停，须核对证据，禁止重放");
    }
    if !unknown.is_empty() {
        state.blocked = true;
        state.worker.take();
        ctx.run_cancel.cancel();
        result["ok"] = json!(false);
        result["outcome_unknown"] = json!(true);
        result["nested_unknown"] = json!(unknown);
        for nested in &unknown {
            ctx.progress.lock().await.unknown.insert(format!(
                "{}:{}",
                nested["tool"].as_str().unwrap_or("unknown"),
                nested["call_id"].as_str().unwrap_or("unknown")
            ));
        }
        ctx.checkpoint().await?;
    }
    if let Some(object) = result.get_mut("result").and_then(Value::as_object_mut) {
        object.insert("tool_images".into(), json!(images.lock().await.clone()));
    }
    state
        .receipts
        .insert(call.into(), (fingerprint, result.clone()));
    Ok(result)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    struct OwnedChild(std::process::Child);
    impl Drop for OwnedChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    fn line(output: &mut std::process::ChildStdout) -> Result<String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut bytes = Vec::new();
        loop {
            let mut byte = [0];
            match output.read(&mut byte) {
                Ok(1) => {
                    bytes.push(byte[0]);
                    if byte[0] == b'\n' {
                        return Ok(String::from_utf8(bytes)?);
                    }
                }
                Ok(_) => anyhow::bail!("sandboxed race helper exited"),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    ensure!(Instant::now() < deadline, "sandboxed race helper timed out");
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
    #[test]
    fn quota_walk_refuses_real_sandboxed_node_directory_symlink_swap() -> Result<()> {
        let scratch = tempfile::Builder::new()
            .prefix("workbench-node-quota-")
            .tempdir_in("/private/tmp")?;
        let path = scratch.path().canonicalize()?;
        let outside = tempfile::Builder::new()
            .prefix("workbench-node-outside-")
            .tempdir_in("/private/tmp")?;
        let outside_path = outside.path().canonicalize()?;
        let outside_file = outside_path.join("outside-synthetic-oversize");
        std::fs::File::create(&outside_file)?.set_len(64000001)?;
        std::fs::create_dir(path.join("slot"))?;
        std::fs::write(path.join("slot/owned"), "private scratch")?;
        let executable=std::env::var_os("WORKBENCH_NODE_TEST_PROGRAM").map(PathBuf::from).unwrap_or_else(||PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../workbench/desktop/node_modules/electron/dist/Electron.app/Contents/MacOS/Electron")).canonicalize()?;
        let digest = crate::types::sha(&std::fs::read(&executable)?);
        let program = sandbox::Program::verify(executable, digest)?;
        let profile = path.join("profile.sb");
        std::fs::write(&profile, sandbox::profile(&program, &path)?)?;
        let source = format!(
            r#"const fs=require('fs');let denied;try{{fs.readFileSync({outside_file});denied='ALLOWED'}}catch(e){{denied=e.code}};console.log('ready:'+denied);require('readline').createInterface({{input:process.stdin}}).on('line',line=>{{if(line==='swap'){{fs.renameSync('slot','park');fs.symlinkSync({outside},'slot');console.log('swapped')}}}})"#,
            outside_file = serde_json::to_string(&outside_file)?,
            outside = serde_json::to_string(&outside_path)?
        );
        let child = std::process::Command::new("/usr/bin/sandbox-exec")
            .arg("-f")
            .arg(profile)
            .arg(&program.path)
            .args(["--no-addons", "--max-old-space-size=256", "-e"])
            .arg(source)
            .env_clear()
            .env("ELECTRON_RUN_AS_NODE", "1")
            .env("HOME", &path)
            .env("TMPDIR", &path)
            .env("PATH", "/usr/bin:/bin")
            .current_dir(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut child = OwnedChild(child);
        let mut output = child.0.stdout.take().context("race helper stdout")?;
        // SAFETY: this owned pipe fd is valid; nonblocking polling provides a bounded
        // test deadline without ever signalling a reused/unowned PID.
        unsafe {
            let flags = libc::fcntl(output.as_raw_fd(), libc::F_GETFL);
            ensure!(flags >= 0, "get pipe flags");
            ensure!(
                libc::fcntl(output.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) == 0,
                "set pipe flags"
            );
        }
        assert_eq!(line(&mut output)?, "ready:EPERM\n");
        let mut swapped = false;
        scratch_size_walk(&path, |_, name| {
            if !swapped && name.to_bytes() == b"slot" {
                child
                    .0
                    .stdin
                    .as_mut()
                    .unwrap()
                    .write_all(b"swap\n")
                    .unwrap();
                child.0.stdin.as_mut().unwrap().flush().unwrap();
                assert_eq!(line(&mut output).unwrap(), "swapped\n");
                swapped = true;
            }
        })?;
        assert!(
            swapped,
            "the real adversarial rename/symlink occurred after fstatat and before openat"
        );
        assert!(
            std::fs::symlink_metadata(path.join("slot"))?
                .file_type()
                .is_symlink()
        );
        // Demonstrate the original Path-based walk's target using only our own
        // synthetic outside fixture; the fd-only quota walk above never follows it.
        let unsafe_path_target = std::fs::read_dir(path.join("slot"))?
            .next()
            .context("outside fixture")??;
        assert_eq!(unsafe_path_target.file_name(), "outside-synthetic-oversize");
        assert!(unsafe_path_target.metadata()?.len() > 64000000);
        scratch_size(&path)?;
        Ok(())
    }
}
