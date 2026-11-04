//! Explicit local TeX jobs: immutable supported-file snapshots, offline untrusted compiler, scoped receipts.
use crate::{
    Workbench,
    types::{now, sha, valid_id},
    workspace::Scope,
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};
use tokio::{io::AsyncReadExt, process::Command};
use tokio_util::sync::CancellationToken;
const VERSION: &str = "0.17.0";
const MAX_SOURCE: usize = 20_000_000;
static ACTIVE: OnceLock<Mutex<HashMap<String, (String, CancellationToken)>>> = OnceLock::new();
fn active() -> &'static Mutex<HashMap<String, (String, CancellationToken)>> {
    ACTIVE.get_or_init(|| Mutex::new(HashMap::new()))
}
fn key(app: &Workbench, scope: &Scope) -> String {
    format!(
        "{}:{}",
        app.data.display(),
        sha(json!([scope.project, scope.thread, scope.root])
            .to_string()
            .as_bytes())
    )
}

fn tool_root(app: &Workbench) -> PathBuf {
    app.data.join("artifact-tools/tectonic-0.17.0")
}
fn binary(app: &Workbench) -> PathBuf {
    tool_root(app).join(if cfg!(windows) {
        "tectonic.exe"
    } else {
        "tectonic"
    })
}
pub(super) fn safe_directory(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)?;
    ensure!(
        path.canonicalize()? == path && !std::fs::symlink_metadata(path)?.is_symlink(),
        "TeX私有目录被重定向"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
fn installed(app: &Workbench) -> Result<Value> {
    let root = tool_root(app);
    ensure!(
        std::fs::metadata(root.join("installation.json"))?.len() <= 64_000,
        "TeX安装回执过大"
    );
    let receipt: Value = serde_json::from_slice(&std::fs::read(root.join("installation.json"))?)?;
    let compiler = binary(app);
    ensure!(
        std::fs::metadata(&compiler)?.len() <= 100_000_000,
        "TeX编译器文件过大"
    );
    ensure!(
        compiler.canonicalize()? == compiler
            && !std::fs::symlink_metadata(&compiler)?.is_symlink()
            && sha(&std::fs::read(&compiler)?) == receipt["binary_sha256"]
            && receipt["version"] == VERSION,
        "TeX编译器身份已变化，请重新准备依赖"
    );
    ensure!(
        root.join("cache").canonicalize()? == root.join("cache"),
        "TeX缓存目录被重定向"
    );
    Ok(receipt)
}
fn project_key(scope: &Scope, project: &str) -> String {
    sha(json!([scope.project, scope.thread, scope.root, project])
        .to_string()
        .as_bytes())
}
fn folder(app: &Workbench, scope: &Scope, raw: &str) -> Result<PathBuf> {
    ensure!(!raw.is_empty(), "缺少TeX项目目录");
    let path = scope.path(app, raw)?;
    ensure!(path.is_dir(), "TeX项目目录不存在");
    super::reject_links(app, scope, raw)?;
    Ok(path)
}
struct Source {
    path: String,
    bytes: Vec<u8>,
}
fn snapshot(
    app: &Workbench,
    scope: &Scope,
    project: &str,
) -> Result<(Vec<Source>, String, Vec<String>)> {
    let root = folder(app, scope, project)?;
    let mut files = Vec::new();
    let mut candidates = Vec::new();
    let mut total = 0usize;
    for entry in walkdir::WalkDir::new(&root)
        .follow_links(false)
        .max_depth(12)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0 || !entry.file_name().to_string_lossy().starts_with('.')
        })
    {
        let entry = entry?;
        ensure!(
            !entry.file_type().is_symlink(),
            "TeX项目含链接，请先移除链接后编译"
        );
        if !entry.file_type().is_file() {
            continue;
        }
        let ext = entry
            .path()
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(
            ext.as_str(),
            "tex" | "sty" | "cls" | "bib" | "bst" | "png" | "jpg" | "jpeg" | "pdf" | "otf" | "ttf"
        ) {
            continue;
        }
        let relative = crate::workspace::project_roots::display(
            app,
            &scope.project,
            &scope.root,
            entry.path(),
        )?;
        ensure!(
            scope.path(app, &relative)? == entry.path(),
            "TeX输入路径已变化"
        );
        let bytes = super::read_file(entry.path())?;
        total = total.saturating_add(bytes.len());
        ensure!(
            files.len() < 1000 && total <= MAX_SOURCE,
            "TeX项目最多1000个输入文件、合计20 MB，每文件5 MB"
        );
        let path = entry
            .path()
            .strip_prefix(&root)?
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("TeX路径编码无效"))?
            .replace('\\', "/");
        if ext == "tex"
            && std::str::from_utf8(&bytes).is_ok_and(|text| {
                text.contains("\\documentclass") || text.contains("\\documentstyle")
            })
        {
            candidates.push(path.clone())
        }
        files.push(Source { path, bytes });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    candidates.sort();
    let digest = sha(json!(
        files
            .iter()
            .map(|file| json!({"path":file.path,"sha256":sha(&file.bytes)}))
            .collect::<Vec<_>>()
    )
    .to_string()
    .as_bytes());
    Ok((files, digest, candidates))
}
fn project(app: &Workbench, scope: &Scope, raw: &str) -> Result<Value> {
    let (files, digest, candidates) = snapshot(app, scope, raw)?;
    let saved = app
        .store
        .entity("latex_project", &project_key(scope, raw))?;
    let selected = saved
        .as_ref()
        .and_then(|saved| saved["main"].as_str())
        .filter(|main| files.iter().any(|file| file.path == *main));
    let main = selected.map(str::to_owned).or_else(|| {
        if candidates.len() == 1 {
            candidates.first().cloned()
        } else {
            None
        }
    });
    Ok(
        json!({"project":raw,"root":scope.root,"main":main,"candidates":candidates,"requires_main_selection":main.is_none(),"project_digest":sha(json!([digest,main]).to_string().as_bytes()),"source_digest":digest,"files":files.iter().map(|file|json!({"path":file.path,"size":file.bytes.len(),"version":sha(&file.bytes)})).collect::<Vec<_>>(),"notice":"只复制受支持输入至私有临时目录。编译离线、禁shell escape；不会覆盖项目文件或自动下载缺包。"}),
    )
}
fn check_job(scope: &Scope, job: &Value) -> Result<()> {
    ensure!(
        job["project_id"] == scope.project
            && job["thread_id"] == scope.thread
            && job["root"] == json!(scope.root),
        "TeX任务不属于当前工作目录"
    );
    ensure!(
        job["kind"] == "latex_setup" || job["kind"] == "latex_compile",
        "任务不是TeX任务"
    );
    Ok(())
}
fn result(app: &Workbench, scope: &Scope, job_id: &str) -> Result<Value> {
    ensure!(valid_id(job_id), "TeX任务身份无效");
    let mut job = app
        .store
        .entity("artifact_job", job_id)?
        .ok_or_else(|| anyhow::anyhow!("TeX任务不存在"))?;
    check_job(scope, &job)?;
    if job["status"] == "running"
        && active()
            .lock()
            .map_err(|_| anyhow::anyhow!("TeX任务锁损坏"))?
            .get(&key(app, scope))
            .is_none_or(|(id, _)| id != job_id)
    {
        job["status"] = json!("interrupted");
        job["error"] = json!("宿主重启/任务结果未确认；保留日志，不自动重编译");
        app.store.put("artifact_job", job_id, job.clone())?;
    }
    if job["status"] == "completed" && job["kind"] == "latex_compile" {
        let pdf = app
            .data
            .join("artifact-jobs")
            .join(job_id)
            .join("output/main.pdf");
        ensure!(
            !std::fs::symlink_metadata(&pdf)?.is_symlink() && pdf.canonicalize()? == pdf,
            "TeX PDF路径已变化"
        );
        let bytes = super::read_file(&pdf)?;
        ensure!(sha(&bytes) == job["pdf_version"], "TeX PDF输出已变化");
        let mut view = super::parse("main.pdf", &bytes)?;
        view["data"] = json!(base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            &bytes
        ));
        job["preview"] = view;
    }
    Ok(job)
}
fn asset() -> Result<(&'static str, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok((
            "aarch64-apple-darwin.tar.gz",
            "a3f1cac7c5678f01661a92212f58480ae3b0634115d880dbc59e2953ded45667",
        )),
        ("macos", "x86_64") => Ok((
            "x86_64-apple-darwin.tar.gz",
            "7c90ef5b6ddb1eb1937e4337add5237b79338e4b9676459fa91187d24d6cdf80",
        )),
        ("linux", "x86_64") => Ok((
            "x86_64-unknown-linux-musl.tar.gz",
            "8533d07f9ccbd7a65824b9e0459041bca34af1eb33daba48f59215593753a3b7",
        )),
        ("linux", "aarch64") => Ok((
            "aarch64-unknown-linux-musl.tar.gz",
            "b10954a95404f3ab2328d2fa59a5ebab8e657f893fab096f98be8db7c0c979b8",
        )),
        ("windows", "x86_64") => Ok((
            "x86_64-pc-windows-msvc.zip",
            "f61ce51f0b0ade1015b7de7ef368541c5424e9756ecbd0d7af97d6d48030845f",
        )),
        _ => anyhow::bail!("官方Tectonic 0.17.0没有本平台已验证的安装资产"),
    }
}
async fn capture<R: tokio::io::AsyncRead + Unpin>(mut reader: R) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let count = reader.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        let remaining = 400_000usize.saturating_sub(bytes.len());
        bytes.extend_from_slice(&buffer[..count.min(remaining)]);
    }
    Ok(bytes)
}
fn sandbox_command(compiler: &Path, job: &Path, cache: &Path) -> Result<Command> {
    #[cfg(target_os = "macos")]
    {
        let quoted = |path: &Path| {
            serde_json::to_string(&path.to_string_lossy()).map_err(anyhow::Error::from)
        };
        let compiler = compiler.canonicalize()?;
        let job = job.canonicalize()?;
        let cache = cache.canonicalize()?;
        let home = job.join("home");
        safe_directory(&home)?;
        let profile = format!(
            "(version 1)(deny default)(allow process-exec (literal {}))(allow process-fork)(allow signal (target self))(allow sysctl-read)(allow file-read-metadata)(allow file-read* file-test-existence (literal \"/\"))(allow file-read* (subpath \"/System\") (subpath \"/usr\") (subpath \"/Library/Fonts\") (subpath \"/private/var/db/timezone\") (literal \"/dev/null\") (literal \"/dev/urandom\") (literal {}) (subpath {}))(allow file-write* (literal \"/dev/null\") (literal \"/dev/stdout\") (literal \"/dev/stderr\"))(allow file-read* file-write* (subpath {}))",
            quoted(&compiler)?,
            quoted(&compiler)?,
            quoted(&cache)?,
            quoted(&job)?
        );
        let mut command = Command::new("/usr/bin/sandbox-exec");
        command.args(["-p", &profile]).arg(compiler);
        Ok(command)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (compiler, job, cache);
        anyhow::bail!("此平台尚无本地TeX受限执行器；不会退回无沙箱编译")
    }
}
static CHILDREN: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
pub(super) async fn run(
    mut command: Command,
    cwd: &Path,
    cache: &Path,
    cancel: &CancellationToken,
    seconds: u64,
) -> Result<(bool, String, bool, Option<u32>)> {
    let _permit = tokio::select! {_=cancel.cancelled()=>anyhow::bail!("本地产物进程已取消"),permit=CHILDREN.acquire()=>permit?};
    safe_directory(&cwd.join("home"))?;
    command
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", cwd.join("home"))
        .env("TECTONIC_CACHE_DIR", cache)
        .env("TMPDIR", cwd)
        .env("LANG", "C.UTF-8")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if cwd.join("fonts.conf").is_file() {
        command
            .env("SAL_USE_VCLPLUGIN", "svp")
            .env("FONTCONFIG_FILE", cwd.join("fonts.conf"))
            .env("XDG_CACHE_HOME", cwd.join("cache"));
    }
    #[cfg(unix)]
    {
        command.process_group(0);
        if command.as_std().get_program() == std::ffi::OsStr::new("/usr/bin/sandbox-exec") {
            unsafe {
                command.pre_exec(|| {
                    for (resource, value) in [
                        (libc::RLIMIT_CPU, 65),
                        (libc::RLIMIT_FSIZE, 32_000_000),
                        (libc::RLIMIT_NOFILE, 256),
                    ] {
                        let limit = libc::rlimit {
                            rlim_cur: value,
                            rlim_max: value,
                        };
                        if libc::setrlimit(resource, &limit) != 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                    }
                    Ok(())
                });
            }
        }
    }
    let mut child = command.spawn()?;
    let pid = child.id();
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("TeX输出管道缺失"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| anyhow::anyhow!("TeX诊断管道缺失"))?;
    let out = tokio::spawn(capture(stdout));
    let err = tokio::spawn(capture(stderr));
    let mut stopped = false;
    let status = tokio::select! {status=child.wait()=>status?,_=cancel.cancelled()=>{stopped=true;#[cfg(unix)]if let Some(pid)=pid{unsafe{libc::kill(-(pid as i32),libc::SIGKILL);}}let _=child.kill().await;child.wait().await?},_=tokio::time::sleep(std::time::Duration::from_secs(seconds))=>{stopped=true;#[cfg(unix)]if let Some(pid)=pid{unsafe{libc::kill(-(pid as i32),libc::SIGKILL);}}let _=child.kill().await;child.wait().await?}};
    let mut log = String::from_utf8_lossy(&out.await??).into_owned();
    log.push_str(&String::from_utf8_lossy(&err.await??));
    Ok((status.success(), log, stopped, pid))
}
async fn setup(app: &Workbench, job: &Path, cancel: &CancellationToken) -> Result<Value> {
    let (suffix, expected) = asset()?;
    let root = tool_root(app);
    safe_directory(&root)?;
    safe_directory(&root.join("cache"))?;
    let url = format!(
        "https://github.com/tectonic-typesetting/tectonic/releases/download/tectonic%40{VERSION}/tectonic-{VERSION}-{suffix}"
    );
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::limited(5))
        .timeout(std::time::Duration::from_secs(120))
        .build()?;
    let mut response = tokio::select! {_=cancel.cancelled()=>anyhow::bail!("依赖安装已取消"),response=client.get(&url).send()=>response?};
    ensure!(
        response.status().is_success(),
        "Tectonic下载失败：{}",
        response.status()
    );
    let mut archive = Vec::new();
    while let Some(bytes) = tokio::select! {_=cancel.cancelled()=>anyhow::bail!("依赖安装已取消"),bytes=response.chunk()=>bytes?}
    {
        ensure!(
            archive.len() + bytes.len() <= 60_000_000,
            "Tectonic发布资产超过60 MB"
        );
        archive.extend_from_slice(&bytes)
    }
    ensure!(sha(&archive) == expected, "Tectonic发布包SHA256不符");
    let executable = if suffix.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&archive))?;
        let file = zip.by_name("tectonic.exe")?;
        ensure!(file.size() <= 100_000_000, "Tectonic解压大小异常");
        let mut bytes = Vec::new();
        file.take(100_000_001).read_to_end(&mut bytes)?;
        bytes
    } else {
        let decoder = flate2::read::GzDecoder::new(std::io::Cursor::new(&archive));
        let mut tar = tar::Archive::new(decoder);
        let mut executable = None;
        for entry in tar.entries()? {
            let entry = entry?;
            if entry.path()? == Path::new("tectonic") {
                ensure!(
                    entry.header().entry_type().is_file() && entry.size() <= 100_000_000,
                    "Tectonic解压条目无效"
                );
                let mut bytes = Vec::new();
                entry.take(100_000_001).read_to_end(&mut bytes)?;
                ensure!(
                    bytes.len() <= 100_000_000 && executable.is_none(),
                    "Tectonic解压大小或重复条目异常"
                );
                executable = Some(bytes);
            }
        }
        executable.ok_or_else(|| anyhow::anyhow!("Tectonic发布包缺少编译器"))?
    };
    ensure!(!cancel.is_cancelled(), "依赖安装已取消");
    crate::config::atomic_write(&binary(app), &executable, true)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(binary(app), std::fs::Permissions::from_mode(0o700))?;
    }
    let warm = job.join("input");
    safe_directory(&warm)?;
    std::fs::write(
        warm.join("main.tex"),
        "\\documentclass{article}\n\\begin{document}Workbench compiler dependency preparation. $x^2$\\end{document}\n",
    )?;
    let mut command = Command::new(binary(app));
    command
        .args(["--untrusted", "--keep-logs", "--outdir"])
        .arg(&warm)
        .arg("main.tex");
    let (ok, log, stopped, _) = run(command, &warm, &root.join("cache"), cancel, 180).await?;
    std::fs::write(job.join("diagnostics.log"), &log)?;
    ensure!(
        ok && !stopped,
        "Tectonic基础包准备失败：{}",
        log.chars()
            .rev()
            .take(1500)
            .collect::<String>()
            .chars()
            .rev()
            .collect::<String>()
    );
    let receipt = json!({"version":VERSION,"release_url":url,"release_sha256":expected,"binary_sha256":sha(&executable),"bundle_source":"https://relay.fullyjustified.net (Tectonic official default; generic built-in starter only, no project document submitted)","prepared_at":now(),"network_notice":"仅此显式依赖准备步骤联网获取官方资源；后续项目编译使用only-cached且网络沙箱关闭。"});
    crate::config::atomic_write(
        &root.join("installation.json"),
        &serde_json::to_vec_pretty(&receipt)?,
        true,
    )?;
    Ok(receipt)
}
static ENGINE_GATE: OnceLock<Arc<tokio::sync::RwLock<()>>> = OnceLock::new();
// The dependency lease intentionally covers the complete install/compile I/O. Owned guards
// preserve that exclusion without borrowing an asynchronous lock guard across awaits.
fn engine_gate() -> Arc<tokio::sync::RwLock<()>> {
    ENGINE_GATE
        .get_or_init(|| Arc::new(tokio::sync::RwLock::new(())))
        .clone()
}
fn diagnostics(log: &str) -> Vec<Value> {
    let regex = regex::Regex::new(r"(?P<path>[^\s:]+\.tex):(?P<line>[0-9]+)").ok();
    log.lines().filter(|line|line.contains("error:")||line.contains("warning:")||line.starts_with('!')).take(100).map(|line|{let location=regex.as_ref().and_then(|regex|regex.captures(line));json!({"severity":if line.contains("warning:"){"warning"}else{"error"},"message":line.chars().take(1500).collect::<String>(),"path":location.as_ref().and_then(|location|location.name("path")).map(|path|path.as_str()),"line":location.as_ref().and_then(|location|location.name("line")).and_then(|line|line.as_str().parse::<u32>().ok())})}).collect()
}
async fn compile(
    app: &Workbench,
    job: &Path,
    files: Vec<Source>,
    main: &str,
    cancel: &CancellationToken,
) -> Result<Value> {
    let receipt = installed(app)?;
    let input = job.join("input");
    let output = job.join("output");
    safe_directory(&input)?;
    safe_directory(&output)?;
    for file in files {
        ensure!(!cancel.is_cancelled(), "TeX编译已取消");
        let path = input.join(&file.path);
        if let Some(parent) = path.parent() {
            safe_directory(parent)?
        }
        crate::config::atomic_write(&path, &file.bytes, true)?;
    }
    let cache = tool_root(app).join("cache").canonicalize()?;
    let mut command = sandbox_command(&binary(app), job, &cache)?;
    command
        .args(["--only-cached", "--untrusted", "--keep-logs", "--outdir"])
        .arg(&output)
        .arg(main);
    let (ok, log, stopped, pid) = run(command, &input, &cache, cancel, 60).await?;
    std::fs::write(job.join("diagnostics.log"), &log)?;
    if stopped {
        return Ok(
            json!({"status":if cancel.is_cancelled(){"cancelled"}else{"timed_out"},"diagnostics":diagnostics(&log),"log_tail":log.chars().rev().take(60000).collect::<String>().chars().rev().collect::<String>(),"pid":pid,"network":false,"shell_escape":false}),
        );
    }
    if !ok {
        return Ok(
            json!({"status":"failed","diagnostics":diagnostics(&log),"log_tail":log.chars().rev().take(60000).collect::<String>().chars().rev().collect::<String>(),"pid":pid,"network":false,"shell_escape":false}),
        );
    }
    let stem = Path::new(main)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| anyhow::anyhow!("TeX主文件名称无效"))?;
    let pdf = output.join(format!("{stem}.pdf"));
    ensure!(
        !std::fs::symlink_metadata(&pdf)?.is_symlink() && pdf.canonicalize()? == pdf,
        "TeX输出路径已变化"
    );
    let bytes = super::read_file(&pdf)?;
    let _ = super::parse("main.pdf", &bytes)?;
    if pdf != output.join("main.pdf") {
        std::fs::rename(pdf, output.join("main.pdf"))?;
    }
    Ok(
        json!({"status":"completed","pdf_version":sha(&bytes),"pdf_size":bytes.len(),"diagnostics":diagnostics(&log),"log_tail":log.chars().rev().take(60000).collect::<String>().chars().rev().collect::<String>(),"pid":pid,"network":false,"shell_escape":false,"compiler":receipt,"effect":"仅私有快照产生PDF，项目源文件未修改"}),
    )
}
struct ActiveGuard(String);
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        if let Ok(mut registry) = active().lock() {
            registry.remove(&self.0);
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
    ensure!(
        Scope::resolve(&app, &scope.project, &scope.thread)?.root == scope.root,
        "TeX工作目录已变化"
    );
    match (method, parts) {
        ("GET", ["status"]) => {
            let receipt = installed(&app).ok();
            let mut jobs = app
                .store
                .entities("artifact_job")?
                .into_iter()
                .filter(|job| {
                    (job["kind"] == "latex_setup" || job["kind"] == "latex_compile")
                        && job["project_id"] == scope.project
                        && job["thread_id"] == scope.thread
                        && job["root"] == json!(scope.root)
                })
                .map(|mut job| {
                    job.as_object_mut().map(|object| object.remove("preview"));
                    job
                })
                .collect::<Vec<_>>();
            jobs.sort_by(|left, right| {
                right["created_at"]
                    .as_str()
                    .cmp(&left["created_at"].as_str())
            });
            jobs.truncate(30);
            return Ok(
                json!({"installed":receipt.is_some(),"installation":receipt,"version":VERSION,"sandbox_available":cfg!(target_os="macos"),"jobs":jobs,"setup_notice":"显式准备时下载SHA256固定的官方编译器和通用基础TeX资源，不发送项目正文；编译固定only-cached、无网络、禁shell escape。"}),
            );
        }
        ("GET", ["project"]) => {
            return project(&app, scope, body["project"].as_str().unwrap_or("."));
        }
        ("GET", ["jobs", job]) => return result(&app, scope, job),
        ("POST", ["jobs", job, "cancel"]) => {
            let record = app
                .store
                .entity("artifact_job", job)?
                .ok_or_else(|| anyhow::anyhow!("TeX任务不存在"))?;
            check_job(scope, &record)?;
            if let Some((_, cancel)) = active()
                .lock()
                .map_err(|_| anyhow::anyhow!("TeX任务锁损坏"))?
                .get(&key(&app, scope))
                .filter(|(current, _)| current == job)
            {
                cancel.cancel();
            }
            return Ok(json!({"cancelling":true,"job_id":job}));
        }
        _ => {}
    }
    ensure!(method == "POST", "TeX请求无效");
    scope.writable(&app, body)?;
    if parts == ["create"] {
        let raw = body["project"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("缺少新TeX项目目录"))?;
        let path = scope.path(&app, raw)?;
        ensure!(
            !path.exists() && path.parent().is_some_and(Path::is_dir),
            "新TeX项目目录必须不存在，且父目录已存在"
        );
        super::reject_links(
            &app,
            scope,
            raw.rsplit_once('/').map(|v| v.0).unwrap_or("."),
        )?;
        let text = body["content"].as_str().unwrap_or(
            "\\documentclass{article}\n\\begin{document}\nHello, local TeX.\n\\end{document}\n",
        );
        ensure!(
            text.len() <= 1_000_000 && !text.contains('\0'),
            "TeX正文无效或过大"
        );
        std::fs::create_dir(&path)?;
        ensure!(path.canonicalize()? == path, "TeX项目目录被重定向");
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path.join("main.tex"))?;
        use std::io::Write;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        app.store.put(
            "latex_project",
            &project_key(scope, raw),
            json!({"project":raw,"main":"main.tex","root":scope.root,"project_id":scope.project,"thread_id":scope.thread,"created_at":now()}),
        )?;
        return project(&app, scope, raw);
    }
    if parts == ["main"] {
        let raw = body["project"].as_str().unwrap_or(".");
        let current = project(&app, scope, raw)?;
        ensure!(
            body["project_digest"] == current["project_digest"],
            "TeX项目已变化，请重新选择主文件"
        );
        let main = body["main"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("缺少TeX主文件"))?;
        ensure!(
            main.ends_with(".tex")
                && current["files"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|file| file["path"] == main),
            "主文件须为此项目内的.tex文件"
        );
        app.store.put(
            "latex_project",
            &project_key(scope, raw),
            json!({"project":raw,"main":main,"root":scope.root,"project_id":scope.project,"thread_id":scope.thread,"updated_at":now()}),
        )?;
        return project(&app, scope, raw);
    }
    ensure!(
        matches!(parts, ["setup"] | ["compile"]) && body["reviewed"] == true,
        "请核对TeX依赖/编译范围后明确开始"
    );
    let kind = if parts == ["setup"] {
        "latex_setup"
    } else {
        "latex_compile"
    };
    let request = body["request_id"]
        .as_str()
        .filter(|id| valid_id(id))
        .ok_or_else(|| anyhow::anyhow!("TeX请求缺少幂等身份"))?;
    let job_id = format!("tex-{request}");
    ensure!(valid_id(&job_id), "TeX请求身份过长");
    let raw = body["project"].as_str().unwrap_or(".").to_owned();
    let mut sources = Vec::new();
    let mut main = String::new();
    let mut source_digest = String::new();
    if kind == "latex_compile" {
        installed(&app)?;
        ensure!(
            cfg!(target_os = "macos"),
            "本平台尚无已验证TeX沙箱；不会无沙箱执行项目"
        );
        let current = project(&app, scope, &raw)?;
        ensure!(
            body["project_digest"] == current["project_digest"],
            "TeX项目来源已变化，请刷新后编译"
        );
        main = current["main"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("项目有多个/没有候选主文件，请先明确选择主文件"))?
            .into();
        let (files, digest, _) = snapshot(&app, scope, &raw)?;
        ensure!(digest == current["source_digest"], "TeX输入在捕获时变化");
        sources = files;
        source_digest = digest;
    }
    let fingerprint = sha(json!([
        scope.project,
        scope.thread,
        scope.root,
        kind,
        raw,
        main,
        source_digest
    ])
    .to_string()
    .as_bytes());
    if let Some(record) = app.store.entity("artifact_job", &job_id)? {
        check_job(scope, &record)?;
        ensure!(
            record["fingerprint"] == fingerprint,
            "TeX请求身份不能复用于不同输入"
        );
        return result(&app, scope, &job_id);
    }
    let scope_key = key(&app, scope);
    let cancel = CancellationToken::new();
    {
        let mut registry = active()
            .lock()
            .map_err(|_| anyhow::anyhow!("TeX任务锁损坏"))?;
        ensure!(
            !registry.contains_key(&scope_key),
            "此聊天已有本地产物任务，请先取消或等待"
        );
        registry.insert(scope_key.clone(), (job_id.clone(), cancel.clone()));
    }
    let directory = app.data.join("artifact-jobs").join(&job_id);
    if let Err(error) = safe_directory(&directory) {
        active()
            .lock()
            .ok()
            .map(|mut registry| registry.remove(&scope_key));
        return Err(error);
    }
    let record = json!({"id":job_id,"kind":kind,"project_id":scope.project,"thread_id":scope.thread,"root":scope.root,"project":raw,"main":main,"source_digest":source_digest,"fingerprint":fingerprint,"status":"running","created_at":now()});
    if let Err(error) = app.store.put("artifact_job", &job_id, record.clone()) {
        active()
            .lock()
            .ok()
            .map(|mut registry| registry.remove(&scope_key));
        return Err(error);
    }
    let mut saved = record.clone();
    tokio::spawn(async move {
        let _guard = ActiveGuard(scope_key);
        let outcome=async{if kind=="latex_setup"{let _gate=tokio::select!{_=cancel.cancelled()=>anyhow::bail!("依赖准备已取消"),gate=engine_gate().write_owned()=>gate};let receipt=setup(&app,&directory,&cancel).await?;Ok(json!({"status":"completed","installation":receipt}))}else{let _gate=tokio::select!{_=cancel.cancelled()=>anyhow::bail!("TeX编译已取消"),gate=engine_gate().read_owned()=>gate};compile(&app,&directory,sources,&main,&cancel).await}}.await;
        match outcome {
            Ok(value) => {
                if let Some(values) = value.as_object() {
                    for (key, value) in values {
                        saved[key] = value.clone();
                    }
                }
            }
            Err(error) => {
                saved["status"] = json!(if cancel.is_cancelled() {
                    "cancelled"
                } else {
                    "failed"
                });
                saved["error"] = json!(error.to_string());
                if let Ok(log) = std::fs::read_to_string(directory.join("diagnostics.log")) {
                    saved["diagnostics"] = json!(diagnostics(&log));
                    saved["log_tail"] = json!(
                        log.chars()
                            .rev()
                            .take(60000)
                            .collect::<String>()
                            .chars()
                            .rev()
                            .collect::<String>()
                    );
                }
            }
        }
        saved["closed_at"] = json!(now());
        let _ = app.store.put(
            "artifact_job",
            saved["id"].as_str().unwrap_or(""),
            saved.clone(),
        );
    });
    Ok(record)
}

/// Stop only this Workbench's owned jobs and wait until their children/pipes have been reaped.
pub async fn shutdown(app: &Workbench) -> Result<()> {
    super::office_render::shutdown(app).await?;
    let prefix = format!("{}:", app.data.display());
    let tokens = active()
        .lock()
        .map_err(|_| anyhow::anyhow!("TeX任务锁损坏"))?
        .iter()
        .filter(|(key, _)| key.starts_with(&prefix))
        .map(|(_, (_, token))| token.clone())
        .collect::<Vec<_>>();
    for token in tokens {
        token.cancel()
    }
    tokio::time::timeout(std::time::Duration::from_secs(8), async {
        loop {
            if !active()
                .lock()
                .map_err(|_| anyhow::anyhow!("TeX任务锁损坏"))?
                .keys()
                .any(|key| key.starts_with(&prefix))
            {
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await
        }
    })
    .await
    .map_err(|_| anyhow::anyhow!("TeX进程未完成取消清理，不能确认退出"))??;
    Ok(())
}
