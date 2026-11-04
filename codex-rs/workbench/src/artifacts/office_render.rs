//! Native Office-to-PDF jobs; only frozen OOXML input enters a network-denied, macro-disabled process.
use crate::{
    Workbench,
    types::{now, sha, valid_id},
    workspace::Scope,
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
const VERSION: &str = "26.8.1";
static WORKLOAD: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
static ACTIVE: OnceLock<Mutex<HashMap<String, (String, CancellationToken)>>> = OnceLock::new();
static ENGINE_GATE: OnceLock<Arc<tokio::sync::RwLock<()>>> = OnceLock::new();
// The dependency lease intentionally covers the complete install/compile I/O. Owned guards
// preserve that exclusion without borrowing an asynchronous lock guard across awaits.
fn engine_gate() -> Arc<tokio::sync::RwLock<()>> {
    ENGINE_GATE
        .get_or_init(|| Arc::new(tokio::sync::RwLock::new(())))
        .clone()
}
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
fn root(app: &Workbench) -> PathBuf {
    app.data.join("artifact-tools/libreoffice-26.8.1")
}
fn bundle(app: &Workbench) -> PathBuf {
    root(app).join("LibreOffice.app")
}
fn binary(app: &Workbench) -> PathBuf {
    bundle(app).join("Contents/MacOS/soffice")
}
fn asset() -> Result<(String, &'static str)> {
    ensure!(
        cfg!(target_os = "macos"),
        "本平台尚无已验证LibreOffice隔离安装器"
    );
    let (arch, file, digest) = match std::env::consts::ARCH {
        "aarch64" => (
            "aarch64",
            "aarch64",
            "ca074e0b13571efb30a31fc531c5f95e997030637325e5d5de92d67aefdf0dfc",
        ),
        "x86_64" => (
            "x86_64",
            "x86-64",
            "4c7464313a529e9074400cbcdc894fc40ac4ef9421ded03b16b5a78d12cb155e",
        ),
        _ => anyhow::bail!("没有本平台已固定摘要的LibreOffice安装资产"),
    };
    Ok((
        format!(
            "https://download.documentfoundation.org/libreoffice/stable/{VERSION}/mac/{arch}/LibreOffice_{VERSION}_MacOS_{file}.dmg"
        ),
        digest,
    ))
}
/// Stable file and internal-link manifest; never follows a link outside the validated app bundle.
fn manifest(path: &Path) -> Result<Value> {
    manifest_tree(path, true)
}
fn file_identity(metadata: &std::fs::Metadata) -> Result<Value> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(json!([
            metadata.dev(),
            metadata.ino(),
            metadata.ctime(),
            metadata.ctime_nsec(),
            metadata.mtime(),
            metadata.mtime_nsec(),
            metadata.len()
        ]))
    }
    #[cfg(not(unix))]
    {
        Ok(json!([
            metadata.len(),
            metadata
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
                .to_string()
        ]))
    }
}
fn manifest_tree(path: &Path, hash_contents: bool) -> Result<Value> {
    ensure!(
        path.canonicalize()? == path && !std::fs::symlink_metadata(path)?.is_symlink(),
        "Office依赖目录被重定向"
    );
    let mut entries = Vec::new();
    let mut total = 0u64;
    for entry in walkdir::WalkDir::new(path)
        .follow_links(false)
        .max_depth(20)
    {
        let entry = entry?;
        if entry.depth() == 0 {
            continue;
        }
        ensure!(entries.len() < 30000, "Office依赖条目过多");
        let relative = entry
            .path()
            .strip_prefix(path)?
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Office依赖路径编码无效"))?
            .replace('\\', "/");
        if entry.file_type().is_symlink() {
            let resolved = entry.path().canonicalize()?;
            ensure!(resolved.starts_with(path), "Office依赖链接越界");
            entries.push(json!({"path":relative,"link":std::fs::read_link(entry.path())?}));
        } else if entry.file_type().is_file() {
            let metadata = entry.metadata()?;
            let identity = file_identity(&metadata)?;
            let size = metadata.len();
            total = total.saturating_add(size);
            ensure!(
                size <= 200_000_000 && total <= 1_200_000_000,
                "Office依赖大小异常"
            );
            ensure!(
                entry.path().canonicalize()? == entry.path(),
                "Office依赖文件被重定向"
            );
            let digest = if hash_contents {
                Some(sha(&std::fs::read(entry.path())?))
            } else {
                None
            };
            ensure!(
                file_identity(&std::fs::metadata(entry.path())?)? == identity,
                "Office依赖验证时变化"
            );
            entries.push(json!({"path":relative,"size":size,"identity":identity,"sha256":digest}));
        } else {
            ensure!(entry.file_type().is_dir(), "Office依赖包含特殊文件");
        }
    }
    entries.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(json!({"files":entries,"size":total}))
}
fn installation_receipt(app: &Workbench) -> Result<Value> {
    let path = root(app).join("installation.json");
    ensure!(
        std::fs::metadata(&path)?.len() <= 10_000_000,
        "Office安装回执过大"
    );
    let receipt: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    ensure!(
        receipt["version"] == VERSION
            && bundle(app).canonicalize()? == bundle(app)
            && binary(app).canonicalize()? == binary(app),
        "Office依赖身份变化，请重新准备"
    );
    ensure!(binary(app).is_file(), "Office编译器缺失");
    Ok(receipt)
}
fn installed(app: &Workbench) -> Result<Value> {
    let receipt = installation_receipt(app)?;
    let mut expected = receipt["manifest"].clone();
    for file in expected["files"]
        .as_array_mut()
        .ok_or_else(|| anyhow::anyhow!("Office安装清单缺失"))?
    {
        if !file["size"].is_null() {
            file["sha256"] = Value::Null;
        }
    }
    ensure!(
        expected == manifest_tree(&bundle(app), false)?,
        "Office依赖完整性变化，请重新准备"
    );
    Ok(receipt)
}
async fn setup(app: &Workbench, job: &Path, cancel: &CancellationToken) -> Result<Value> {
    let (url, expected) = asset()?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::limited(5))
        .timeout(std::time::Duration::from_secs(600))
        .build()?;
    let mut response = tokio::select! {_=cancel.cancelled()=>anyhow::bail!("Office准备已取消"),value=client.get(&url).send()=>value?};
    ensure!(
        response.status().is_success(),
        "Office下载失败：{}",
        response.status()
    );
    // Bound the official release before reading it into memory; it is never supplied by a document.
    let mut archive = Vec::new();
    while let Some(bytes) = tokio::select! {_=cancel.cancelled()=>anyhow::bail!("Office准备已取消"),value=response.chunk()=>value?}
    {
        ensure!(
            archive.len() + bytes.len() <= 400_000_000,
            "Office发布包超过400 MB"
        );
        archive.extend_from_slice(&bytes)
    }
    install_release(app, job, cancel, archive, &url, expected).await
}
async fn install_release(
    app: &Workbench,
    job: &Path,
    cancel: &CancellationToken,
    archive: Vec<u8>,
    url: &str,
    expected: &str,
) -> Result<Value> {
    ensure!(sha(&archive) == expected, "Office官方发布包SHA256不符");
    let dmg = job.join("release.dmg");
    std::fs::write(&dmg, archive)?;
    let mount = job.join("mount");
    super::latex::safe_directory(&mount)?;
    mount_receipt(job, url, expected)?;
    let mut attach = Command::new("/usr/bin/hdiutil");
    attach
        .args(["attach", "-readonly", "-nobrowse", "-mountpoint"])
        .arg(&mount)
        .arg(&dmg);
    let (ok, log, stopped, _) = super::latex::run(attach, job, job, cancel, 60).await?;
    std::fs::write(job.join("diagnostics.log"), &log)?;
    // Even a cancelled attach may already have mounted: detach the owned mountpoint on every path.
    let copied = async {
        ensure!(ok && !stopped, "Office发布包只读挂载失败：{log}");
        let source = mount.join("LibreOffice.app");
        ensure!(source.is_dir(), "官方镜像缺少LibreOffice.app");
        let staging = job.join("LibreOffice.app");
        let mut copy = Command::new("/usr/bin/ditto");
        copy.arg(&source).arg(&staging);
        let (ok, log, stopped, _) = super::latex::run(copy, job, job, cancel, 120).await?;
        ensure!(ok && !stopped, "Office依赖复制失败：{log}");
        let manifest = manifest(&staging)?;
        Ok::<_, anyhow::Error>((staging, manifest))
    }
    .await;
    let clean = CancellationToken::new();
    let mut detach = Command::new("/usr/bin/hdiutil");
    detach.args(["detach", "-force"]).arg(&mount);
    let (detached, detach_log, _, _) = super::latex::run(detach, job, job, &clean, 30).await?;
    ensure!(
        detached || !mount.join("LibreOffice.app").exists(),
        "Office私有镜像尚未卸载：{detach_log}"
    );
    let (staging, manifest) = copied?;
    ensure!(!cancel.is_cancelled(), "Office准备已取消");
    super::latex::safe_directory(&root(app))?;
    let old = root(app).join("previous.app");
    if old.exists() {
        std::fs::remove_dir_all(&old)?;
    }
    if bundle(app).exists() {
        std::fs::rename(bundle(app), &old)?;
    }
    if let Err(error) = std::fs::rename(&staging, bundle(app)) {
        if old.exists() {
            let _ = std::fs::rename(&old, bundle(app));
        }
        return Err(error.into());
    }
    let receipt = json!({"version":VERSION,"release_url":url,"release_sha256":expected,"manifest":manifest,"prepared_at":now(),"integrity":"pinned release SHA256 plus full initial file SHA256; every conversion validates entire file tree, links, OS dev/inode/ctime/mtime/size; any change requires reinstall","license":"MPL-2.0; see bundled Contents/Resources/LICENSE* and credits","network_notice":"仅显式准备下载官方软件，项目转换不联网。"});
    crate::config::atomic_write(
        &root(app).join("installation.json"),
        &serde_json::to_vec_pretty(&receipt)?,
        true,
    )?;
    if old.exists() {
        std::fs::remove_dir_all(old)?;
    }
    Ok(receipt)
}
fn sandbox(app: &Workbench, job: &Path, ipc: &Path) -> Result<Command> {
    ensure!(
        cfg!(target_os = "macos"),
        "此平台尚无已验证Office隔离执行器"
    );
    let app_root = bundle(app).canonicalize()?;
    let executable = binary(app).canonicalize()?;
    let quoted =
        |path: &Path| serde_json::to_string(&path.to_string_lossy()).map_err(anyhow::Error::from);
    let job = job.canonicalize()?;
    let profile = format!(
        "(version 1)(deny default)(allow process-exec (literal {}))(allow process-fork)(allow signal (target self))(allow sysctl-read)(allow file-read-metadata)(allow file-read* file-test-existence (literal \"/\"))(allow file-read* (subpath \"/System\") (subpath \"/usr\") (subpath \"/Library/Fonts\") (subpath \"/private/var/db/timezone\") (literal \"/dev/null\") (literal \"/dev/urandom\") (subpath {}))(allow file-write* (literal \"/dev/null\") (literal \"/dev/stdout\") (literal \"/dev/stderr\"))(allow file-read* file-write* (subpath {}))(allow mach-lookup (global-name \"com.apple.system.opendirectoryd.libinfo\") (global-name \"com.apple.PowerManagement.control\"))",
        quoted(&executable)?,
        quoted(&app_root)?,
        quoted(&job)?
    );
    // Only directory inodes on the captured paths, never arbitrary sibling file contents.
    let parents = job
        .ancestors()
        .chain(app_root.ancestors())
        .filter(|path| path.is_dir())
        .map(|path| quoted(path).map(|value| format!(" (literal {value})")))
        .collect::<Result<Vec<_>>>()?
        .join("");
    let profile = format!(
        "{profile}(allow file-read* (require-all (vnode-type DIRECTORY) (require-any {parents})))(allow file-read* file-write* (subpath {}))(allow network-bind (local unix-socket (subpath {})))(allow network-inbound (local unix-socket (subpath {})))(allow network-outbound (remote unix-socket (subpath {})))(allow mach-lookup (global-name \"com.apple.system.notification_center\") (global-name \"com.apple.distributed_notifications@Uv3\") (global-name \"com.apple.SystemConfiguration.configd\"))",
        quoted(ipc)?,
        quoted(ipc)?,
        quoted(ipc)?,
        quoted(ipc)?
    );
    let mut command = Command::new("/usr/bin/sandbox-exec");
    command.args(["-p", &profile]).arg(executable);
    Ok(command)
}
struct IpcDirectory(PathBuf);
impl IpcDirectory {
    fn create() -> Result<Self> {
        ensure!(
            cfg!(target_os = "macos"),
            "Office IPC requires tested macOS host"
        );
        let path = Path::new("/private/tmp").join(format!(
            "wblo-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..12]
        ));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path)?;
        ensure!(path.canonicalize()? == path, "Office IPC目录被重定向");
        Ok(Self(path))
    }
}
impl Drop for IpcDirectory {
    fn drop(&mut self) {
        if self.0.canonicalize().ok().as_ref() == Some(&self.0) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
fn private_services(app: &Workbench, job: &Path) -> Result<url::Url> {
    let path = bundle(app).join("Contents/Resources/services/services.rdb");
    ensure!(
        std::fs::metadata(&path)?.len() <= 5_000_000,
        "Office服务注册文件过大"
    );
    let mut tree = super::xml::parse(&std::fs::read_to_string(path)?)?;
    let components = tree
        .child_mut("components")
        .ok_or_else(|| anyhow::anyhow!("Office服务注册缺少components"))?;
    for component in components.children_mut() {
        component.children.retain(|item| !matches!(item,super::xml::Item::Element(node) if node.local()=="implementation" && node.attr("name")=="org.openoffice.lingu.MacOSXSpellChecker"));
    }
    components.children.retain(|item|!matches!(item,super::xml::Item::Element(node) if node.local()=="component" && !node.children().any(|child|child.local()=="implementation")));
    // The system spellchecker initializes AppKit; its private exclusion avoids screen/clipboard services.
    let path = job.join("services.rdb");
    std::fs::write(&path, super::xml::render(&tree)?)?;
    url::Url::from_file_path(path).map_err(|_| anyhow::anyhow!("Office私有服务路径无效"))
}
async fn render(
    app: &Workbench,
    job: &Path,
    bytes: Vec<u8>,
    ext: &str,
    cancel: &CancellationToken,
) -> Result<Value> {
    let _workload = tokio::select! {_=cancel.cancelled()=>anyhow::bail!("Office转换已取消"),permit=WORKLOAD.acquire()=>permit?};
    let receipt = installed(app)?;
    for directory in ["profile/user", "output", "cache"] {
        super::latex::safe_directory(&job.join(directory))?;
    }
    let (render_bytes, frozen_fields) = super::office_policy::freeze_presentation_fields(&bytes)?;
    let passive_charts = super::office_policy::passive_native_charts(&render_bytes)?;
    let props=[("DisableMacrosExecution","true"),("MacroSecurityLevel","3"),("DisableActiveContent",if passive_charts{"false"}else{"true"}),("DisableOLEAutomation","true"),("DisablePythonRuntime","true")].iter().map(|(name,value)|format!("<item oor:path=\"/org.openoffice.Office.Common/Security/Scripting\"><prop oor:name=\"{name}\" oor:op=\"fuse\"><value>{value}</value></prop></item>")).collect::<String>();
    std::fs::write(
        job.join("profile/user/registrymodifications.xcu"),
        format!(
            "<?xml version=\"1.0\"?><oor:items xmlns:oor=\"http://openoffice.org/2001/registry\">{props}</oor:items>"
        ),
    )?;
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('"', "&quot;")
    };
    std::fs::write(
        job.join("fonts.conf"),
        format!(
            "<?xml version=\"1.0\"?><fontconfig><dir>/System/Library/Fonts</dir><dir>/Library/Fonts</dir><cachedir>{}</cachedir></fontconfig>",
            escape(&job.join("cache").to_string_lossy())
        ),
    )?;
    let filename = format!("document.{ext}");
    std::fs::write(job.join(&filename), &render_bytes)?;
    let profile_url = url::Url::from_directory_path(job.join("profile"))
        .map_err(|_| anyhow::anyhow!("Office私有配置路径无效"))?;
    let services = private_services(app, job)?;
    let ipc = IpcDirectory::create()?;
    let mut command = sandbox(app, job, &ipc.0)?;
    command
        .arg(format!("-env:UserInstallation={profile_url}"))
        .arg(format!("-env:OSL_SOCKET_PATH={}", ipc.0.display()))
        .arg(format!("-env:URE_MORE_SERVICES={services}"))
        .args([
            "--headless",
            "--nologo",
            "--nodefault",
            "--norestore",
            "--unaccept=all",
            "--convert-to",
            "pdf",
            "--outdir",
            "output",
        ])
        .arg(&filename);
    let (ok, log, stopped, pid) = super::latex::run(command, job, job, cancel, 60).await?;
    std::fs::write(job.join("diagnostics.log"), &log)?;
    if stopped {
        return Ok(
            json!({"status":if cancel.is_cancelled(){"cancelled"}else{"timed_out"},"pid":pid,"log_tail":log}),
        );
    }
    ensure!(ok, "Office转换失败：{log}");
    let path = job.join("output/document.pdf");
    ensure!(
        !std::fs::symlink_metadata(&path)?.is_symlink() && path.canonicalize()? == path,
        "Office输出路径无效"
    );
    let pdf = super::read_file(&path)?;
    let parsed = super::parse("document.pdf", &pdf)?;
    Ok(
        json!({"status":"completed","pdf_version":sha(&pdf),"pdf_size":pdf.len(),"pages":parsed["parts"].as_array().map(Vec::len),"pid":pid,"log_tail":log,"network":false,"macros":false,"active_content":false,"python_runtime":false,"passive_native_charts":passive_charts,"frozen_presentation_fields":frozen_fields,"render_input_version":sha(&render_bytes),"compiler_version":receipt["version"],"notice":format!("本地LibreOffice按已保存快照排版。{}仅检查为无活动嵌入/字段/外部关系的原生图表可加载；其他输入保持活动内容禁用。字体、复杂Office功能可能与Microsoft Office不同。",if frozen_fields>0{format!("私有渲染副本的{frozen_fields}个PPT页码/日期字段使用已保存文字，不重新求值；来源文件不变。") }else{String::new()})}),
    )
}
fn check(scope: &Scope, job: &Value) -> Result<()> {
    ensure!(
        job["project_id"] == scope.project
            && job["thread_id"] == scope.thread
            && job["root"] == json!(scope.root),
        "Office任务不属于当前工作目录"
    );
    Ok(())
}
fn result(app: &Workbench, scope: &Scope, id: &str) -> Result<Value> {
    ensure!(valid_id(id), "Office任务身份无效");
    let mut record = app
        .store
        .entity("artifact_job", id)?
        .ok_or_else(|| anyhow::anyhow!("Office任务不存在"))?;
    check(scope, &record)?;
    ensure!(
        record["kind"] == "office_setup" || record["kind"] == "office_render",
        "任务不是Office任务"
    );
    if record["status"] == "running"
        && active()
            .lock()
            .map_err(|_| anyhow::anyhow!("Office任务锁损坏"))?
            .get(&key(app, scope))
            .is_none_or(|(job, _)| job != id)
    {
        record["status"] = json!("interrupted");
        record["error"] = json!("进程中断，保留回执；不会自动重放转换或安装");
        app.store.put("artifact_job", id, record.clone())?;
    }
    if record["status"] == "completed" && record["kind"] == "office_render" {
        let path = app
            .data
            .join("artifact-jobs")
            .join(id)
            .join("output/document.pdf");
        ensure!(
            path.canonicalize()? == path && !std::fs::symlink_metadata(&path)?.is_symlink(),
            "Office输出目录已变化"
        );
        let bytes = super::read_file(&path)?;
        ensure!(sha(&bytes) == record["pdf_version"], "OfficePDF身份已变化");
        record["preview"] = super::parse("document.pdf", &bytes)?;
    }
    record["cleanup_available"] = json!(
        record["kind"] == "office_setup"
            && record["status"] != "running"
            && record["mount_cleanup"]["status"] != "completed"
            && app
                .data
                .join("artifact-jobs")
                .join(id)
                .join("mount-receipt.json")
                .is_file()
    );
    Ok(record)
}
struct ActiveGuard(String);
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        if let Ok(mut items) = active().lock() {
            items.remove(&self.0);
        }
    }
}
fn mount_receipt(job: &Path, url: &str, digest: &str) -> Result<()> {
    let archive = job.join("release.dmg");
    let mount = job.join("mount");
    ensure!(
        archive.canonicalize()? == archive && mount.canonicalize()? == mount,
        "Office安装路径被重定向"
    );
    let value = json!({"job_id":job.file_name().and_then(|id|id.to_str()),"archive":archive,"mount":mount,"release_url":url,"release_sha256":digest,"archive_identity":file_identity(&std::fs::metadata(&archive)?)?,"created_at":now()});
    crate::config::atomic_write(
        &job.join("mount-receipt.json"),
        &serde_json::to_vec_pretty(&value)?,
        true,
    )
}
fn plist_value<'a>(dictionary: &'a super::xml::Node, key: &str) -> Option<&'a super::xml::Node> {
    let mut nodes = dictionary.children();
    while let Some(name) = nodes.next() {
        let value = nodes.next()?;
        if name.local() == "key" && name.text() == key {
            return Some(value);
        }
    }
    None
}
fn matching_mount(info: &str, archive: &Path, mount: &Path) -> Result<bool> {
    let info=info.replace(r#"<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#,"");
    let tree = super::xml::parse(&info)?;
    let dictionary = tree
        .child("plist")
        .and_then(|root| root.child("dict"))
        .ok_or_else(|| anyhow::anyhow!("系统挂载索引格式无效"))?;
    let images = plist_value(dictionary, "images")
        .ok_or_else(|| anyhow::anyhow!("系统挂载索引缺少images"))?;
    for image in images.children() {
        let source = plist_value(image, "image-path").map(super::xml::Node::text);
        let entities = plist_value(image, "system-entities");
        let owns_mount = entities.is_some_and(|entities| {
            entities.children().any(|entity| {
                plist_value(entity, "mount-point").is_some_and(|point| {
                    Path::new(&point.text()).canonicalize().ok().as_deref() == Some(mount)
                })
            })
        });
        if owns_mount {
            ensure!(
                source.is_some_and(
                    |source| Path::new(&source).canonicalize().ok().as_deref() == Some(archive)
                ),
                "私有挂载点的实际镜像与安装回执不匹配，拒绝卸载"
            );
            return Ok(true);
        }
    }
    Ok(false)
}
async fn cleanup_mount(app: &Workbench, scope: &Scope, id: &str, body: &Value) -> Result<Value> {
    scope.writable(app, body)?;
    ensure!(
        body["reviewed"] == true,
        "请明确确认清理此安装回执的私有挂载"
    );
    let mut record = result(app, scope, id)?;
    ensure!(
        record["kind"] == "office_setup" && record["status"] != "running",
        "仅可清理已中断/结束的Office安装任务"
    );
    ensure!(
        active()
            .lock()
            .map_err(|_| anyhow::anyhow!("Office任务锁损坏"))?
            .get(&key(app, scope))
            .is_none_or(|(current, _)| current != id),
        "Office安装仍由当前宿主执行"
    );
    let job = app.data.join("artifact-jobs").join(id);
    ensure!(job.canonicalize()? == job, "Office任务路径被重定向");
    let path = job.join("mount-receipt.json");
    ensure!(
        path.canonicalize()? == path
            && !std::fs::symlink_metadata(&path)?.is_symlink()
            && std::fs::metadata(&path)?.len() <= 64_000,
        "Office私有挂载回执无效"
    );
    let receipt: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let archive = job.join("release.dmg");
    let mount = job.join("mount");
    let (url, digest) = asset()?;
    ensure!(
        receipt["job_id"] == id
            && receipt["archive"] == json!(archive)
            && receipt["mount"] == json!(mount)
            && receipt["release_url"] == url
            && receipt["release_sha256"] == digest,
        "Office安装回执不匹配官方私有任务"
    );
    ensure!(
        archive.canonicalize()? == archive
            && mount.canonicalize()? == mount
            && !std::fs::symlink_metadata(&archive)?.is_symlink()
            && receipt["archive_identity"] == file_identity(&std::fs::metadata(&archive)?)?,
        "Office安装镜像身份已变化"
    );
    let clean = CancellationToken::new();
    let mut info = Command::new("/usr/bin/hdiutil");
    info.args(["info", "-plist"]);
    let (ok, output, stopped, _) = super::latex::run(info, &job, &job, &clean, 15).await?;
    ensure!(ok && !stopped, "无法核实系统实际挂载身份，未卸载");
    let mounted = matching_mount(&output, &archive, &mount)?;
    if mounted {
        let mut detach = Command::new("/usr/bin/hdiutil");
        detach.args(["detach", "-force"]).arg(&mount);
        let (ok, _, stopped, _) = super::latex::run(detach, &job, &job, &clean, 30).await?;
        ensure!(ok && !stopped, "私有安装镜像未确认卸载，保留回执以便核对");
    }
    record["mount_cleanup"] =
        json!({"status":"completed","detached":mounted,"closed_at":now(),"replayed_install":false});
    app.store.put("artifact_job", id, record.clone())?;
    record["cleanup_available"] = json!(false);
    Ok(record)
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
        "Office工作目录已变化"
    );
    match (method, parts) {
        ("GET", ["status"]) => {
            let receipt = installation_receipt(&app).ok();
            let mut jobs = Vec::new();
            for record in app
                .store
                .entities("artifact_job")?
                .into_iter()
                .filter(|record| {
                    record["project_id"] == scope.project
                        && record["thread_id"] == scope.thread
                        && record["root"] == json!(scope.root)
                        && (record["kind"] == "office_setup" || record["kind"] == "office_render")
                })
            {
                let id = record["id"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("Office回执身份缺失"))?;
                let record = if record["status"] == "running" {
                    result(&app, scope, id)?
                } else {
                    record
                };
                jobs.push(json!({"id":record["id"],"kind":record["kind"],"path":record["path"],"source_version":record["source_version"],"status":record["status"],"created_at":record["created_at"]}));
            }
            jobs.sort_by(|a, b| b["created_at"].as_str().cmp(&a["created_at"].as_str()));
            jobs.truncate(20);
            return Ok(
                json!({"jobs":jobs,"installed":receipt.is_some(),"version":VERSION,"sandbox_available":cfg!(target_os="macos"),"installation":receipt.as_ref().map(|item|json!({"version":item["version"],"release_url":item["release_url"],"prepared_at":item["prepared_at"]})),"setup_notice":"显式下载约300 MB官方LibreOffice并校验固定SHA256；独立配置、无宏、无网络转换，不改系统应用或已有配置。"}),
            );
        }
        ("GET", ["jobs", id]) => return result(&app, scope, id),
        ("POST", ["jobs", id, "cleanup"]) => return cleanup_mount(&app, scope, id, body).await,
        ("POST", ["jobs", id, "cancel"]) => {
            let record = result(&app, scope, id)?;
            check(scope, &record)?;
            if let Some((_, token)) = active()
                .lock()
                .map_err(|_| anyhow::anyhow!("Office任务锁损坏"))?
                .get(&key(&app, scope))
                .filter(|(job, _)| job == id)
            {
                token.cancel()
            }
            return Ok(json!({"cancelling":true,"job_id":id}));
        }
        _ => {}
    }
    ensure!(
        method == "POST" && matches!(parts, ["setup"] | ["render"]),
        "Office请求无效"
    );
    scope.writable(&app, body)?;
    ensure!(body["reviewed"] == true, "请明确核对Office转换或安装范围");
    let request = body["request_id"]
        .as_str()
        .filter(|id| valid_id(id))
        .ok_or_else(|| anyhow::anyhow!("Office请求缺少幂等身份"))?;
    let id = format!("office-{request}");
    ensure!(valid_id(&id), "Office请求身份过长");
    let setup_job = parts == ["setup"];
    let mut bytes = Vec::new();
    let mut ext = String::new();
    let mut path = String::new();
    let mut version = String::new();
    if !setup_job {
        installation_receipt(&app)?;
        ensure!(cfg!(target_os = "macos"), "本平台尚无Office隔离执行器");
        path = body["path"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Office转换缺少路径"))?
            .into();
        let source = scope.path(&app, &path)?;
        ext = source
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        ensure!(
            matches!(ext.as_str(), "docx" | "pptx" | "xlsx"),
            "仅接受DOCX/PPTX/XLSX快照"
        );
        bytes = super::read_file(&source)?;
        version = sha(&bytes);
        ensure!(
            body["version"] == version,
            "Office来源版本已变化，请重新读取后排版"
        );
        super::parse(&format!("document.{ext}"), &bytes)?;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes))?;
        for n in 0..zip.len() {
            let entry = zip.by_index(n)?;
            let name = entry.name()?.to_ascii_lowercase();
            ensure!(
                !name.ends_with("vbaproject.bin") && !name.contains("/activex/"),
                "此预览入口拒绝嵌入宏或ActiveX组件"
            );
        }
    }
    let fingerprint = sha(json!([
        scope.project,
        scope.thread,
        scope.root,
        setup_job,
        path,
        version
    ])
    .to_string()
    .as_bytes());
    if let Some(record) = app.store.entity("artifact_job", &id)? {
        check(scope, &record)?;
        ensure!(
            record["fingerprint"] == fingerprint,
            "Office幂等身份不能复用于不同输入"
        );
        return result(&app, scope, &id);
    }
    let key = key(&app, scope);
    let cancel = CancellationToken::new();
    {
        let mut registry = active()
            .lock()
            .map_err(|_| anyhow::anyhow!("Office任务锁损坏"))?;
        ensure!(
            !registry.contains_key(&key),
            "此聊天已有Office任务，请等待或取消"
        );
        registry.insert(key.clone(), (id.clone(), cancel.clone()));
    }
    let guard = ActiveGuard(key);
    let directory = app.data.join("artifact-jobs").join(&id);
    super::latex::safe_directory(&directory)?;
    let record = json!({"id":id,"kind":if setup_job{"office_setup"}else{"office_render"},"project_id":scope.project,"thread_id":scope.thread,"root":scope.root,"path":path,"source_version":version,"fingerprint":fingerprint,"status":"running","created_at":now()});
    app.store.put("artifact_job", &id, record.clone())?;
    let mut saved = record.clone();
    tokio::spawn(async move {
        let _guard = guard;
        let outcome=async{if setup_job{let _gate=tokio::select!{_=cancel.cancelled()=>anyhow::bail!("Office准备取消"),gate=engine_gate().write_owned()=>gate};let receipt=setup(&app,&directory,&cancel).await?;Ok(json!({"status":"completed","installation": {"version":receipt["version"],"prepared_at":receipt["prepared_at"]},"mount_cleanup":{"status":"completed","detached":true,"closed_at":now(),"replayed_install":false}}))}else{let _gate=tokio::select!{_=cancel.cancelled()=>anyhow::bail!("Office转换取消"),gate=engine_gate().read_owned()=>gate};render(&app,&directory,bytes,&ext,&cancel).await}}.await;
        match outcome {
            Ok(value) => {
                if let Some(fields) = value.as_object() {
                    for (key, value) in fields {
                        saved[key] = value.clone()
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
                    saved["log_tail"] = json!(log.chars().take(60000).collect::<String>())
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
pub async fn shutdown(app: &Workbench) -> Result<()> {
    let prefix = format!("{}:", app.data.display());
    let tokens = active()
        .lock()
        .map_err(|_| anyhow::anyhow!("Office任务锁损坏"))?
        .iter()
        .filter(|(key, _)| key.starts_with(&prefix))
        .map(|(_, (_, token))| token.clone())
        .collect::<Vec<_>>();
    for token in tokens {
        token.cancel()
    }
    tokio::time::timeout(std::time::Duration::from_secs(40), async {
        loop {
            if !active()
                .lock()
                .map_err(|_| anyhow::anyhow!("Office任务锁损坏"))?
                .keys()
                .any(|key| key.starts_with(&prefix))
            {
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await
        }
    })
    .await
    .map_err(|_| anyhow::anyhow!("Office进程尚未完成回收/卸载私有镜像"))??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    #[test]
    fn office_manifest_rejects_external_links_and_identity_changes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?;
        let app = path.join("app");
        std::fs::create_dir(&app)?;
        std::fs::write(app.join("file"), "original")?;
        let before = manifest(&app)?;
        std::fs::write(app.join("file"), "changed")?;
        assert_ne!(before, manifest(&app)?);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(path.join("outside"), app.join("escape"))?;
            std::fs::write(path.join("outside"), "private")?;
            assert!(manifest(&app).is_err());
        }
        Ok(())
    }
    #[test]
    fn mount_lookup_requires_both_private_archive_and_exact_mount_point() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let archive = root.join("release.dmg");
        let other = root.join("other.dmg");
        let mount = root.join("mount");
        std::fs::write(&archive, "official fixture")?;
        std::fs::write(&other, "other volume")?;
        std::fs::create_dir(&mount)?;
        let info = |source: &Path| {
            format!(
                r#"<?xml version="1.0"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>images</key><array><dict><key>image-path</key><string>{}</string><key>system-entities</key><array><dict><key>mount-point</key><string>{}</string></dict></array></dict></array></dict></plist>"#,
                source.display(),
                mount.display()
            )
        };
        assert!(matching_mount(&info(&archive), &archive, &mount)?);
        assert!(matching_mount(&info(&other), &archive, &mount).is_err());
        let absent = root.join("absent");
        std::fs::create_dir(&absent)?;
        assert!(!matching_mount(&info(&archive), &archive, &absent)?);
        Ok(())
    }
    #[cfg(target_os = "macos")]
    #[tokio::test]
    #[ignore = "Requires SHA-verified official LibreOffice26.8.1 DMG and real DOCX/PPTX fixtures; no fake converter"]
    async fn real_official_office_install_dispatch_layout_scope_version_cancel_and_integrity()
    -> Result<()> {
        let asset_path = std::env::var_os("WORKBENCH_TEST_LIBREOFFICE_DMG")
            .ok_or_else(|| anyhow::anyhow!("Set WORKBENCH_TEST_LIBREOFFICE_DMG"))?;
        let fixture_root = std::env::var_os("WORKBENCH_TEST_OFFICE_FIXTURES")
            .ok_or_else(|| anyhow::anyhow!("Set WORKBENCH_TEST_OFFICE_FIXTURES"))?;
        let temporary = tempfile::tempdir()?;
        let source = temporary.path().join("root");
        std::fs::create_dir(&source)?;
        let app = Workbench::open(temporary.path().join("data"), source)?;
        let scope = Scope::resolve(&app, "default", "")?;
        let install_job = app.data.join("test-office-install");
        super::super::latex::safe_directory(&install_job)?;
        let (url, expected) = asset()?;
        let receipt = install_release(
            &app,
            &install_job,
            &CancellationToken::new(),
            std::fs::read(asset_path)?,
            &url,
            expected,
        )
        .await?;
        assert_eq!(receipt["release_sha256"], expected);
        assert!(!install_job.join("mount/LibreOffice.app").exists());
        assert!(installed(&app).is_ok());
        async fn finished(app: &Arc<Workbench>, scope: &Scope, id: &str) -> Result<Value> {
            tokio::time::timeout(std::time::Duration::from_secs(60), async {
                loop {
                    let record =
                        handle(app.clone(), scope, "GET", &["jobs", id], &json!({})).await?;
                    if record["status"] != "running" {
                        return Ok(record);
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(30)).await
                }
            })
            .await?
        }
        for (ext, required) in [
            ("docx", "Local Office fixture"),
            ("pptx", "Local slide fixture"),
        ] {
            let bytes = std::fs::read(Path::new(&fixture_root).join(format!("sample.{ext}")))?;
            let raw = format!("sample.{ext}");
            std::fs::write(scope.root.join(&raw), &bytes)?;
            let body = json!({"root":scope.root,"path":raw,"version":sha(&bytes),"request_id":format!("real-{ext}"),"reviewed":true});
            let job = handle(app.clone(), &scope, "POST", &["render"], &body).await?;
            let done = finished(
                &app,
                &scope,
                job["id"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("Missing job id"))?,
            )
            .await?;
            assert_eq!(done["status"], "completed", "{done}");
            assert_eq!(done["network"], false);
            assert_eq!(done["macros"], false);
            assert_eq!(done["pages"], 2);
            assert!(
                done["preview"]["parts"].to_string().contains(required),
                "{done}"
            );
            assert_eq!(std::fs::read(scope.root.join(&raw))?, bytes);
            let repeated = handle(app.clone(), &scope, "POST", &["render"], &body).await?;
            assert_eq!(repeated["id"], job["id"]);
            assert_eq!(repeated["status"], "completed");
            let mut stale = body.clone();
            stale["version"] = json!("stale");
            stale["request_id"] = json!(format!("stale-{ext}"));
            assert!(
                handle(app.clone(), &scope, "POST", &["render"], &stale)
                    .await
                    .is_err()
            );
            let mut wrong = scope.clone();
            wrong.thread = "other".into();
            assert!(result(&app, &wrong, job["id"].as_str().unwrap_or("")).is_err());
        }
        // Reopen real native OOXML structure edits with the genuine converter too.
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 2).write_to(&mut png, image::ImageFormat::Png)?;
        let image = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
        for ext in ["docx", "pptx", "xlsx"] {
            let raw = format!("objects.{ext}");
            if ext == "xlsx" {
                let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
                for (name, content) in [
                    (
                        "[Content_Types].xml",
                        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
                    ),
                    (
                        "_rels/.rels",
                        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
                    ),
                    (
                        "xl/workbook.xml",
                        r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Data" sheetId="1" r:id="r1"/></sheets></workbook>"#,
                    ),
                    (
                        "xl/_rels/workbook.xml.rels",
                        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
                    ),
                    (
                        "xl/worksheets/sheet1.xml",
                        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Month</t></is></c><c r="B1" t="inlineStr"><is><t>Revenue</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>January</t></is></c><c r="B2"><v>12</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>February</t></is></c><c r="B3"><v>18</v></c></row></sheetData></worksheet>"#,
                    ),
                ] {
                    use std::io::Write;
                    z.start_file(name, zip::write::SimpleFileOptions::default())?;
                    z.write_all(content.as_bytes())?;
                }
                std::fs::write(scope.root.join(&raw), z.finish()?.into_inner())?;
            } else {
                std::fs::copy(
                    scope.root.join(format!("sample.{ext}")),
                    scope.root.join(&raw),
                )?;
            }
            let before = crate::artifacts::view(&app, &scope, &raw)?;
            let mut chart = json!({"kind":"insert_chart","chart_type":"bar","title":"Native object chart","labels":["January","February"],"series":[{"name":"Revenue","values":[12,18]}],"bbox":{"x":500,"y":180,"width":400,"height":260}});
            let operations = if ext == "docx" {
                json!([{"kind":"add_paragraph","text":"Inserted object paragraph"},{"kind":"insert_image","name":"local.png","data":image,"bbox":{"width":50,"height":50}},chart])
            } else if ext == "pptx" {
                let slide = before["structure"]["sections"][0]["id"]
                    .as_str()
                    .unwrap_or("");
                chart["slide"] = json!(slide);
                chart["chart_type"] = json!("scatter");
                chart["labels"] = json!(["1", "2"]);
                json!([{"kind":"insert_image","slide":slide,"name":"local.png","data":image,"bbox":{"x":900,"y":50,"width":50,"height":50}},chart,{"kind":"add_slide","template":"two-column","title":"Inserted native slide"},{"kind":"import_slides","data":base64::engine::general_purpose::STANDARD.encode(std::fs::read(scope.root.join("sample.pptx"))?)}])
            } else {
                json!([{"kind":"format_range","sheet":"xl/worksheets/sheet1.xml","range":"A1:B3","style":{"bold":true,"fill":"#DDEEFF"}},{"kind":"add_chart","sheet":"xl/worksheets/sheet1.xml","range":"A1:B3","chart_type":"bar","title":"Native spreadsheet chart"}])
            };
            let saved = crate::artifacts::save(
                &app,
                &scope,
                &json!({"root":scope.root,"path":raw,"version":before["version"],"parts":[],"operations":operations}),
            )?;
            let bytes = std::fs::read(scope.root.join(&raw))?;
            if let Some(path) = std::env::var_os("WORKBENCH_TEST_OFFICE_OUTPUTS") {
                std::fs::create_dir_all(&path)?;
                std::fs::write(Path::new(&path).join(&raw), &bytes)?;
            }
            let body = json!({"root":scope.root,"path":raw,"version":saved["version"],"request_id":format!("real-objects-{ext}"),"reviewed":true});
            let job = handle(app.clone(), &scope, "POST", &["render"], &body).await?;
            let done = finished(&app, &scope, job["id"].as_str().unwrap_or("")).await?;
            assert_eq!(
                done["status"],
                "completed",
                "native object reopen: {}",
                json!({"status":done["status"],"error":done["error"],"log_tail":done["log_tail"]})
            );
            if ext == "pptx" {
                assert_eq!(
                    done["pages"], 5,
                    "template imports should produce five actual native pages: {done}"
                );
            }
            assert_eq!(
                done["passive_native_charts"], true,
                "new native chart input must pass the strict policy"
            );
            if ext == "pptx" {
                assert!(
                    done["frozen_presentation_fields"]
                        .as_u64()
                        .is_some_and(|count| count > 0)
                );
                assert_ne!(done["render_input_version"], saved["version"]);
            } else {
                assert_eq!(done["render_input_version"], saved["version"]);
            }
            let text = done["preview"]["parts"].to_string();
            assert!(
                text.contains(if ext == "docx" {
                    "Inserted object paragraph"
                } else if ext == "pptx" {
                    "Inserted native slide"
                } else {
                    "Native spreadsheet chart"
                }),
                "native text missing: {}",
                json!({"path":raw,"policy":done["passive_native_charts"],"parts":done["preview"]["parts"]})
            );
            assert!(
                text.contains(if ext == "xlsx" {
                    "Native spreadsheet chart"
                } else {
                    "Native object chart"
                }),
                "native chart missing: {}",
                json!({"path":raw,"policy":done["passive_native_charts"],"parts":done["preview"]["parts"],"log_tail":done["log_tail"]})
            );
            assert_eq!(std::fs::read(scope.root.join(&raw))?, bytes);
        }
        let bytes = std::fs::read(scope.root.join("sample.docx"))?;
        let body = json!({"root":scope.root,"path":"sample.docx","version":sha(&bytes),"request_id":"real-cancel","reviewed":true});
        let job = handle(app.clone(), &scope, "POST", &["render"], &body).await?;
        handle(
            app.clone(),
            &scope,
            "POST",
            &["jobs", job["id"].as_str().unwrap_or(""), "cancel"],
            &json!({}),
        )
        .await?;
        let done = finished(&app, &scope, job["id"].as_str().unwrap_or("")).await?;
        assert_eq!(done["status"], "cancelled");
        shutdown(&app).await?;
        std::fs::write(
            bundle(&app).join("Contents/Resources/workbench-extra"),
            "tampered",
        )?;
        assert!(installed(&app).is_err());
        // Simulate an abrupt previous host after attaching its own pinned installer image.
        let cold_id = "office-cold-recovery";
        let cold = app.data.join("artifact-jobs").join(cold_id);
        super::super::latex::safe_directory(&cold)?;
        super::super::latex::safe_directory(&cold.join("mount"))?;
        std::fs::hard_link(install_job.join("release.dmg"), cold.join("release.dmg"))?;
        mount_receipt(&cold, &url, expected)?;
        app.store.put("artifact_job",cold_id,json!({"id":cold_id,"kind":"office_setup","project_id":scope.project,"thread_id":scope.thread,"root":scope.root,"status":"running","created_at":now()}))?;
        let mut attach = Command::new("/usr/bin/hdiutil");
        attach
            .args(["attach", "-readonly", "-nobrowse", "-mountpoint"])
            .arg(cold.join("mount"))
            .arg(cold.join("release.dmg"));
        let (ok, _, stopped, _) =
            super::super::latex::run(attach, &cold, &cold, &CancellationToken::new(), 60).await?;
        ensure!(ok && !stopped, "cold recovery fixture did not mount");
        let outcome = async {
            let record = handle(app.clone(), &scope, "GET", &["jobs", cold_id], &json!({})).await?;
            ensure!(
                record["status"] == "interrupted" && record["cleanup_available"] == true,
                "cold receipt not recoverable"
            );
            ensure!(
                handle(
                    app.clone(),
                    &scope,
                    "POST",
                    &["jobs", cold_id, "cleanup"],
                    &json!({"root":scope.root,"reviewed":false})
                )
                .await
                .is_err(),
                "unreviewed cleanup accepted"
            );
            ensure!(
                cold.join("mount/LibreOffice.app").is_dir(),
                "unreviewed request detached volume"
            );
            let receipt_path = cold.join("mount-receipt.json");
            let original = std::fs::read(&receipt_path)?;
            let mut wrong: Value = serde_json::from_slice(&original)?;
            wrong["archive"] = json!(install_job.join("release.dmg"));
            std::fs::write(&receipt_path, serde_json::to_vec(&wrong)?)?;
            ensure!(
                handle(
                    app.clone(),
                    &scope,
                    "POST",
                    &["jobs", cold_id, "cleanup"],
                    &json!({"root":scope.root,"reviewed":true})
                )
                .await
                .is_err(),
                "mismatched private receipt accepted"
            );
            ensure!(
                cold.join("mount/LibreOffice.app").is_dir(),
                "mismatched receipt detached a volume"
            );
            std::fs::write(&receipt_path, original)?;
            let cleared = handle(
                app.clone(),
                &scope,
                "POST",
                &["jobs", cold_id, "cleanup"],
                &json!({"root":scope.root,"reviewed":true}),
            )
            .await?;
            ensure!(
                cleared["mount_cleanup"]["status"] == "completed"
                    && cleared["mount_cleanup"]["detached"] == true
                    && cleared["mount_cleanup"]["replayed_install"] == false,
                "cleanup receipt missing"
            );
            ensure!(
                !cold.join("mount/LibreOffice.app").exists(),
                "owned installer remains mounted"
            );
            let repeat = handle(
                app.clone(),
                &scope,
                "POST",
                &["jobs", cold_id, "cleanup"],
                &json!({"root":scope.root,"reviewed":true}),
            )
            .await?;
            ensure!(
                repeat["mount_cleanup"]["detached"] == false,
                "cleanup was replayed against another mount"
            );
            Ok::<_, anyhow::Error>(())
        }
        .await;
        // On assertion/error, explicitly unmount only the image this fixture just attached.
        if cold.join("mount/LibreOffice.app").exists() {
            let mut detach = Command::new("/usr/bin/hdiutil");
            detach.args(["detach", "-force"]).arg(cold.join("mount"));
            let _ =
                super::super::latex::run(detach, &cold, &cold, &CancellationToken::new(), 30).await;
        }
        outcome?;
        Ok(())
    }
}
