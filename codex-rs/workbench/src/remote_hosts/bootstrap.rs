//! Reviewed headless bundles, transported by SSH stdin. No remote package manager,
//! shell profile installation, password prompts, agent forwarding or PID killing.
use super::{Profile, Workbench};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, OnceLock},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

const KIND: &str = "remote_bootstrap";
const MAX_PACKAGE: u64 = 1_073_741_824;
const MAX_EXPANDED: u64 = 3_221_225_472;
type ActiveKey = (PathBuf, String, String);
fn active() -> &'static Mutex<HashSet<ActiveKey>> {
    static ACTIVE: OnceLock<Mutex<HashSet<ActiveKey>>> = OnceLock::new();
    ACTIVE.get_or_init(|| Mutex::new(HashSet::new()))
}
struct Guard(ActiveKey);
impl Drop for Guard {
    fn drop(&mut self) {
        if let Ok(mut all) = active().lock() {
            all.remove(&self.0);
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct FileRecord {
    sha256: String,
    size: u64,
    executable: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    version: String,
    platform: String,
    arch: String,
    protocol: u32,
    build: Value,
    files: BTreeMap<String, FileRecord>,
}
fn digest(profile: &Profile) -> Result<String> {
    let mut target = profile.clone();
    target.name.clear();
    target.expected_host_id.clear();
    Ok(crate::types::sha(&serde_json::to_vec(&target)?))
}
pub(super) fn guard_profile_change(
    app: &Workbench,
    old: &Profile,
    next: Option<&Profile>,
) -> Result<()> {
    let state = app.store.entity(KIND, &old.id)?.unwrap_or(Value::Null);
    if matches!(
        state["status"].as_str(),
        Some("started" | "transferring" | "starting" | "stopping" | "unknown")
    ) {
        ensure!(
            next.is_some_and(|next| digest(next).ok() == digest(old).ok()),
            "请先停止或核查这条SSH安装收据，再更改连接目标、Token或删除主机"
        );
    }
    Ok(())
}
fn quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
fn hash_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut bytes = [0; 65536];
    loop {
        let n = file.read(&mut bytes)?;
        if n == 0 {
            break;
        }
        hash.update(&bytes[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn validate_package(path: &Path) -> Result<Manifest> {
    let metadata = std::fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file() && !metadata.is_symlink() && metadata.len() <= MAX_PACKAGE,
        "安装包须为不超过1GiB的普通tar.gz文件"
    );
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(std::fs::File::open(path)?));
    let mut files = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut total = 0u64;
    let mut manifest = None;
    for entry in archive.entries()? {
        let mut entry = entry?;
        let raw = entry.path()?.into_owned();
        ensure!(
            raw.components().all(|c| matches!(c, Component::Normal(_))),
            "安装包路径不能越界"
        );
        let name = raw
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("安装包路径须为UTF-8"))?
            .trim_end_matches('/')
            .to_owned();
        ensure!(
            name == "runtime" || name.starts_with("runtime/"),
            "安装包只能包含runtime目录"
        );
        ensure!(
            name.len() <= 1000
                && !name.contains('\\')
                && !name.chars().any(char::is_control)
                && seen.insert(name.clone())
                && seen.len() <= 80_000,
            "安装包路径重复、过长或无效"
        );
        let kind = entry.header().entry_type();
        ensure!(
            kind.is_file() || kind.is_dir(),
            "安装包不能包含链接或特殊文件"
        );
        let mode = entry.header().mode()?;
        ensure!(mode & 0o7000 == 0, "安装包不能包含特殊执行权限");
        if kind.is_dir() {
            continue;
        }
        total = total
            .checked_add(entry.size())
            .ok_or_else(|| anyhow::anyhow!("安装包过大"))?;
        ensure!(total <= MAX_EXPANDED, "安装包解压后超过3GiB");
        if name == "runtime/manifest.json" {
            ensure!(entry.size() <= 8_000_000, "安装包清单过大");
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            manifest = Some(serde_json::from_slice::<Manifest>(&bytes)?);
            continue;
        }
        let mut hash = Sha256::new();
        let mut bytes = [0; 65536];
        let mut size = 0;
        loop {
            let n = entry.read(&mut bytes)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            hash.update(&bytes[..n]);
        }
        files.insert(
            name.strip_prefix("runtime/")
                .ok_or_else(|| anyhow::anyhow!("安装包文件必须位于runtime目录"))?
                .into(),
            FileRecord {
                sha256: format!("{:x}", hash.finalize()),
                size,
                executable: mode & 0o111 != 0,
            },
        );
    }
    let manifest = manifest.ok_or_else(|| {
        anyhow::anyhow!("缺少runtime/manifest.json；请使用remote-package.cjs生成受审运行包")
    })?;
    ensure!(
        manifest.schema == 1
            && manifest.protocol == 1
            && manifest.version == env!("CARGO_PKG_VERSION")
            && matches!(manifest.platform.as_str(), "darwin" | "linux")
            && matches!(manifest.arch.as_str(), "arm64" | "aarch64" | "x86_64"),
        "安装包版本、协议或平台不兼容"
    );
    ensure!(
        manifest.build["app_server"] == true
            && manifest.build["engine"] == "app-server"
            && manifest.build["version"] == manifest.version,
        "安装包必须包含官方app-server"
    );
    ensure!(
        manifest.files == files
            && files.get("codex-workbench").is_some_and(|f| f.executable)
            && files.contains_key("web/index.html"),
        "安装包文件、权限或校验和与清单不符"
    );
    Ok(manifest)
}
fn private_dir(path: &Path) -> Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        ensure!(
            meta.is_dir() && !meta.is_symlink(),
            "安装记录目录不能重定向"
        );
        return Ok(());
    }
    std::fs::create_dir(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
fn snapshot(app: &Workbench, path: &str) -> Result<(PathBuf, String, Manifest)> {
    let source = Path::new(path);
    ensure!(
        source.is_absolute() && path.ends_with(".tar.gz"),
        "请选择本机tar.gz运行包的绝对路径"
    );
    let meta = std::fs::symlink_metadata(source)?;
    ensure!(
        meta.is_file() && !meta.is_symlink() && meta.len() <= MAX_PACKAGE,
        "安装包不是普通文件或过大"
    );
    let directory = app.data.join("remote-bootstrap");
    private_dir(&directory)?;
    let temporary = directory.join(format!(".package-{}", uuid::Uuid::new_v4()));
    let result = (|| -> Result<_> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut target = options.open(&temporary)?;
        let copied = std::io::copy(
            &mut std::fs::File::open(source)?.take(MAX_PACKAGE + 1),
            &mut target,
        )?;
        ensure!(copied <= MAX_PACKAGE, "安装包过大");
        target.flush()?;
        target.sync_all()?;
        let manifest = validate_package(&temporary)?;
        let hash = hash_file(&temporary)?;
        let final_path = directory.join(format!("{hash}.tar.gz"));
        match std::fs::hard_link(&temporary, &final_path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                ensure!(
                    std::fs::symlink_metadata(&final_path)?.is_file()
                        && !std::fs::symlink_metadata(&final_path)?.is_symlink()
                        && hash_file(&final_path)? == hash,
                    "安装包缓存已变化"
                )
            }
            Err(error) => return Err(error.into()),
        };
        Ok((final_path, hash, manifest))
    })();
    let _ = std::fs::remove_file(temporary);
    result
}
fn ssh(profile: &Profile, program: &Path, script: &str) -> Command {
    let mut command = Command::new(program);
    if !profile.use_ssh_config {
        command.args(["-F", "/dev/null"]);
    }
    command.args([
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "ForwardAgent=no",
        "-o",
        "ExitOnForwardFailure=yes",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=2",
        "-p",
        &profile.ssh_port.to_string(),
    ]);
    if !profile.identity_file.is_empty() {
        command.args(["-i", &profile.identity_file]);
    }
    if !profile.proxy_jump.is_empty() {
        command.args(["-J", &profile.proxy_jump]);
    }
    command
        .arg(format!("{}@{}", profile.ssh_user, profile.ssh_host))
        .arg(format!("/bin/sh -c {}", quoted(script)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}
async fn invoke(
    profile: &Profile,
    program: &Path,
    script: &str,
    input: Input<'_>,
    seconds: u64,
) -> Result<Vec<u8>> {
    let mut child = ssh(profile, program, script)
        .spawn()
        .map_err(|_| anyhow::anyhow!("无法启动SSH客户端"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow::anyhow!("SSH标准输入管道不可用"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("SSH标准输出管道不可用"))?;
    let work = async {
        let output = async {
            let mut bytes = Vec::new();
            stdout.take(1_000_001).read_to_end(&mut bytes).await?;
            ensure!(bytes.len() <= 1_000_000, "远端安装响应过大");
            Ok::<_, anyhow::Error>(bytes)
        };
        let write = async {
            match input {
                Input::Bytes(bytes) => stdin.write_all(bytes).await?,
                Input::File(path) => {
                    tokio::io::copy(&mut tokio::fs::File::open(path).await?, &mut stdin).await?;
                }
            }
            stdin.shutdown().await?;
            drop(stdin);
            Ok::<_, anyhow::Error>(())
        };
        let (bytes, _) = tokio::try_join!(output, write)?;
        ensure!(
            child.wait().await?.success(),
            "SSH安装步骤未确认成功；请核对主机信任、依赖、端口和安装收据"
        );
        Ok(bytes)
    };
    tokio::time::timeout(std::time::Duration::from_secs(seconds), work)
        .await
        .map_err(|_| anyhow::anyhow!("SSH安装步骤超时，结果可能未知；请先核查收据"))?
}
enum Input<'a> {
    Bytes(&'a [u8]),
    File(&'a Path),
}
const PROBE: &str = r#"set -eu
printf 'NEXUS_BOOTSTRAP_1\n'; uname -s; uname -m
command -v tar >/dev/null; command -v gzip >/dev/null; command -v curl >/dev/null
if command -v shasum >/dev/null; then printf 'shasum\n'; elif command -v sha256sum >/dev/null; then printf 'sha256sum\n'; else exit 21; fi
if command -v node >/dev/null; then node --version; else printf 'node-unavailable\n'; fi
"#;
fn base_script(record: &Value) -> Result<String> {
    let owner = record["owner"].as_str().unwrap_or("");
    let operation = record["id"].as_str().unwrap_or("");
    let profile = record["profile_id"].as_str().unwrap_or("");
    ensure!(
        uuid::Uuid::parse_str(owner).is_ok()
            && crate::types::valid_id(profile)
            && crate::types::valid_id(operation),
        "安装收据标识无效"
    );
    let suffix = format!(".local/share/nexus-workbench/{owner}/{profile}");
    Ok(format!(
        r#"set -eu
umask 077
case "$HOME" in /*) ;; *) exit 20;; esac
base="$HOME"/{suffix}
op="$base/operations"/{operation}
owner={owner}
profile={profile}
operation={operation}
expected={checksum}
port={port}
check_owner() {{ [ ! -L "$base" ] && [ -d "$base" ] && [ ! -L "$base/owner" ] && [ "$(cat "$base/owner")" = "$owner/$profile" ]; }}
check_op() {{ check_owner; [ ! -L "$base/operations" ] && [ ! -L "$op" ] && [ -d "$op" ] && [ ! -L "$op/receipt.json" ] && [ ! -L "$op/package.sha256" ] && [ ! -L "$op/state" ] && [ ! -L "$op/stop" ] && [ ! -L "$op/build.json" ] && [ "$(cat "$op/package.sha256")" = "$expected" ]; }}
checksum() {{ if command -v shasum >/dev/null; then shasum -a 256 "$1"; else sha256sum "$1"; fi; }}
identity() {{ printf 'x-workbench-desktop-token: %s\nOrigin: http://127.0.0.1:%s\n' "$token" "$port" | curl --silent --fail --max-time 2 --header @- "http://127.0.0.1:$port/api/host-identity"; }}
report() {{ check_op; state=$(cat "$op/state"); case "$state" in uploaded|starting|started|exited|stopping|stopped) ;; *) exit 26;; esac; printf '{{"receipt":'; cat "$op/receipt.json"; printf ',"state":"%s","build":' "$state"; if [ -f "$op/build.json" ]; then cat "$op/build.json"; else printf null; fi; printf ',"identity":'; if [ -n "${{token:-}}" ]; then identity || printf null; else printf null; fi; printf '}}\n'; }}
"#,
        suffix = quoted(&suffix),
        owner = quoted(owner),
        profile = quoted(profile),
        operation = quoted(operation),
        checksum = quoted(record["package_sha256"].as_str().unwrap_or("")),
        port = record["remote_port"].as_u64().unwrap_or(0)
    ))
}
fn upload_script(record: &Value) -> Result<String> {
    let mut script = base_script(record)?;
    script.push_str(r#"for directory in "$HOME/.local" "$HOME/.local/share" "$HOME/.local/share/nexus-workbench" "$HOME/.local/share/nexus-workbench/$owner"; do [ ! -L "$directory" ]; if [ ! -e "$directory" ]; then mkdir "$directory"; fi; [ -d "$directory" ]; done
if [ ! -e "$base" ]; then mkdir "$base"; printf '%s' "$owner/$profile" > "$base/owner"; fi
check_owner
for directory in "$base/operations" "$base/data" "$base/workspace"; do [ ! -L "$directory" ]; if [ ! -e "$directory" ]; then mkdir "$directory"; fi; [ -d "$directory" ]; done
mkdir "$op"
printf '%s' "$expected" > "$op/package.sha256"
"#);
    let receipt = json!({"schema":1,"id":record["id"],"owner":record["owner"],"profile_id":record["profile_id"],"package_sha256":record["package_sha256"],"version":record["manifest"]["version"],"remote_port":record["remote_port"]});
    script.push_str(&format!("printf '%s' {} > \"$op/receipt.json\"\nprintf transferring > \"$op/state\"\ncat > \"$op/package.tar.gz\"\n[ \"$(checksum \"$op/package.tar.gz\" | cut -d ' ' -f 1)\" = \"$expected\" ]\nprintf uploaded > \"$op/state\"\n",quoted(&receipt.to_string())));
    Ok(script)
}
fn start_script(record: &Value) -> Result<String> {
    let mut script = base_script(record)?;
    if let Some(hash) = record["manifest"]["files"]["codex-workbench-js-host"]["sha256"].as_str() {
        script.push_str(&format!(
            "export WORKBENCH_JS_HOST_SHA256={}\n",
            quoted(hash)
        ));
    }
    script.push_str(r#"IFS= read -r token
check_op
[ "$(cat "$op/state")" = uploaded ]
[ "$(checksum "$op/package.tar.gz" | cut -d ' ' -f 1)" = "$expected" ]
# Refuse a foreign or earlier service; never stop a process by guessed PID.
if curl --silent --max-time 2 --output /dev/null "http://127.0.0.1:$port/api/host-identity"; then exit 27; fi
mkdir "$op/release"
tar -xzf "$op/package.tar.gz" -C "$op/release"
runtime="$op/release/runtime"
"$runtime/codex-workbench" --build-info > "$op/build.json"
cat > "$op/launch.sh" <<'NEXUS_LAUNCH'
#!/bin/sh
set -u
op=$1; base=$2; port=$3; runtime="$op/release/runtime"
export WORKBENCH_BROWSER_SERVICE="$runtime/browser/dist/server.js"
if [ -x "$runtime/codex-workbench-js-host" ]; then export WORKBENCH_JS_HOST="$runtime/codex-workbench-js-host"; fi
if [ -x "$runtime/computer-use/NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use" ]; then export WORKBENCH_COMPUTER_HELPER="$runtime/computer-use/NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use"; fi
# A private stop marker closes only this launcher's stdin lease. The runtime
# then performs its existing graceful shutdown; no PID can be reused here.
(while [ ! -f "$op/stop" ]; do printf '\n' || exit; sleep 1; done) | "$runtime/codex-workbench" --web "$runtime/web" --data "$base/data" --workspace "$base/workspace" --port "$port"
printf exited > "$op/state"
NEXUS_LAUNCH
printf starting > "$op/state"
WORKBENCH_DESKTOP_TOKEN="$token" nohup /bin/sh "$op/launch.sh" "$op" "$base" "$port" </dev/null > "$op/runtime.log" 2>&1 &
attempt=0
while [ "$attempt" -lt 20 ]; do if identity >/dev/null; then printf started > "$op/state"; report; exit 0; fi; [ "$(cat "$op/state")" != exited ] || break; attempt=$((attempt + 1)); sleep 1; done
exit 28
"#);
    Ok(script)
}
fn inspect_script(record: &Value) -> Result<String> {
    Ok(base_script(record)? + "IFS= read -r token\nreport\n")
}
fn stop_script(record: &Value) -> Result<String> {
    Ok(base_script(record)?
        + r#"IFS= read -r token
check_op
printf stopping > "$op/state"
printf stop > "$op/stop"
attempt=0
while [ "$attempt" -lt 20 ]; do state=$(cat "$op/state"); if [ "$state" = exited ] || [ "$state" = stopped ]; then printf stopped > "$op/state"; report; exit 0; fi; attempt=$((attempt + 1)); sleep 1; done
exit 29
"#)
}
fn verify_report(record: &Value, value: &Value, profile: &Profile) -> Result<()> {
    let receipt = &value["receipt"];
    ensure!(
        receipt["schema"] == 1
            && receipt["id"] == record["id"]
            && receipt["owner"] == record["owner"]
            && receipt["profile_id"] == record["profile_id"]
            && receipt["package_sha256"] == record["package_sha256"]
            && receipt["remote_port"] == record["remote_port"],
        "远端安装收据不属于本次操作"
    );
    if !value["build"].is_null() {
        ensure!(
            value["build"] == record["manifest"]["build"],
            "远端运行版本或构建功能与受审包不一致"
        );
    }
    if !value["identity"].is_null() {
        ensure!(
            value["identity"]["protocol"] == 1
                && value["identity"]["host_id"]
                    .as_str()
                    .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok()),
            "远端主机身份不兼容"
        );
        ensure!(
            profile.expected_host_id.is_empty()
                || value["identity"]["host_id"] == profile.expected_host_id,
            "远端安装身份与已信任主机不一致"
        );
    }
    Ok(())
}
fn public(mut value: Value) -> Value {
    if let Some(map) = value.as_object_mut() {
        map.remove("snapshot");
        map.remove("profile_digest");
    }
    if let Some(preview) = value.get_mut("model_copy").and_then(Value::as_object_mut) {
        preview.remove("source_digest");
    }
    value
}
/// A dedicated, fail-closed receiving endpoint. Older runtimes have no such
/// route, so a transfer cannot fall back to an unconditional settings PUT.
pub(super) async fn model_transfer(
    app: Arc<Workbench>,
    method: &str,
    body: &Value,
) -> Result<Value> {
    let host = crate::navigation::host_identity(&app)?;
    if method == "GET" {
        let current = app.model.lock().await;
        let receipt = app
            .store
            .entity("remote_model_copy", "current")?
            .unwrap_or(Value::Null);
        let transfer_id = if receipt["digest"] == crate::types::sha(&serde_json::to_vec(&*current)?)
        {
            receipt["id"].clone()
        } else {
            Value::Null
        };
        return Ok(
            json!({"host_id":host["host_id"],"protocol":1,"configured":current.configured(),"settings_exist":app.data.join("model-settings.json").exists(),"transfer_id":transfer_id}),
        );
    }
    ensure!(
        method == "POST"
            && body["reviewed"] == true
            && body["target_host_id"] == host["host_id"]
            && body["transfer_id"]
                .as_str()
                .is_some_and(crate::types::valid_id),
        "模型复制须明确审核并绑定目标主机身份"
    );
    let _gate = app.configuration_gate.acquire().await?;
    ensure!(!app.store.busy()?, "目标有运行中的任务，不能复制模型设置");
    let mut current = app.model.lock().await;
    ensure!(
        !current.configured()
            && std::fs::symlink_metadata(app.data.join("model-settings.json"))
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
        "目标已有模型设置；为保护已有配置，复制不会覆盖"
    );
    let next = crate::config::ModelSettings::default().updated(body["settings"].clone())?;
    next.save(&app.data)?;
    *current = next;
    app.store.put("remote_model_copy","current",json!({"id":body["transfer_id"],"digest":crate::types::sha(&serde_json::to_vec(&*current)?)}))?;
    Ok(json!({"host_id":host["host_id"],"copied":true,"model":current.public()}))
}
fn model_script(record: &Value, copy: bool) -> Result<String> {
    let host = record["remote"]["identity"]["host_id"]
        .as_str()
        .unwrap_or("");
    ensure!(
        uuid::Uuid::parse_str(host).is_ok(),
        "安装收据没有有效主机身份"
    );
    let mut script = base_script(record)?;
    script.push_str("IFS= read -r token\ncheck_op\n");
    // Curl receives its authorization header from a private temporary file;
    // request body remains a stdin stream, never a command argument or receipt.
    script.push_str(&format!(r#"headers="$op/.model-headers-{nonce}"
[ ! -e "$headers" ] && [ ! -L "$headers" ]
trap 'rm -f "$headers"' EXIT HUP INT TERM
printf 'x-workbench-desktop-token: %s\nOrigin: http://127.0.0.1:%s\nContent-Type: application/json\n' "$token" "$port" > "$headers"
"#,nonce=uuid::Uuid::new_v4()));
    script.push_str(if copy {"curl --fail --silent --max-time 15 --header @\"$headers\" --request POST --data-binary @- \"http://127.0.0.1:$port/api/remote-bootstrap/model-settings\"\n"}else{"curl --fail --silent --max-time 5 --header @\"$headers\" \"http://127.0.0.1:$port/api/remote-bootstrap/model-settings\"\n"});
    Ok(script)
}
pub(super) async fn handle(
    app: Arc<Workbench>,
    profile: &Profile,
    method: &str,
    parts: &[&str],
    body: &Value,
) -> Result<Value> {
    handle_with_program(
        app,
        profile,
        method,
        parts,
        body,
        Path::new(if cfg!(windows) {
            "ssh.exe"
        } else {
            "/usr/bin/ssh"
        }),
    )
    .await
}
async fn handle_with_program(
    app: Arc<Workbench>,
    profile: &Profile,
    method: &str,
    parts: &[&str],
    body: &Value,
    program: &Path,
) -> Result<Value> {
    super::validate(profile)?;
    ensure!(profile.transport == "ssh", "运行包安装仅用于SSH主机");
    let current = app.store.entity(KIND, &profile.id)?;
    if method == "GET" && parts.is_empty() {
        let mut value = current.unwrap_or(Value::Null);
        if matches!(
            value["status"].as_str(),
            Some("transferring" | "starting" | "stopping")
        ) && !active()
            .lock()
            .map_err(|_| anyhow::anyhow!("安装操作锁不可用"))?
            .contains(&(
                app.data.clone(),
                profile.id.clone(),
                value["id"].as_str().unwrap_or("").into(),
            ))
        {
            value["status"] = json!("unknown");
        }
        return Ok(
            json!({"operation":public(value),"version":env!("CARGO_PKG_VERSION"),"package_schema":1}),
        );
    }
    ensure!(method == "POST", "不支持的安装操作");
    if parts == ["review"] {
        ensure!(
            !current.as_ref().is_some_and(|v| matches!(
                v["status"].as_str(),
                Some("transferring" | "starting" | "stopping" | "started" | "unknown")
            )),
            "已有远端安装待停止或核查，不能重放"
        );
        ensure!(
            (32..=256).contains(&profile.token.len()) && profile.token.is_ascii(),
            "安装前请保存32至256字符的远端私有Token"
        );
        let input = body["package_path"].as_str().unwrap_or("");
        let (snapshot, hash, manifest) = snapshot(&app, input)?;
        let probe =
            String::from_utf8(invoke(profile, program, PROBE, Input::Bytes(&[]), 30).await?)?;
        let lines = probe.lines().collect::<Vec<_>>();
        ensure!(
            lines.len() == 5 && lines[0] == "NEXUS_BOOTSTRAP_1",
            "远端环境探测响应不兼容"
        );
        let os = match lines[1] {
            "Darwin" => "darwin",
            "Linux" => "linux",
            _ => "unsupported",
        };
        let arch = match lines[2] {
            "arm64" | "aarch64" => "arm64",
            "x86_64" => "x86_64",
            _ => "unsupported",
        };
        ensure!(
            manifest.platform == os && manifest.arch.replace("aarch64", "arm64") == arch,
            "远端系统或CPU与运行包不匹配"
        );
        let operation = json!({"id":crate::types::id("bootstrap"),"profile_id":profile.id,"profile_digest":digest(profile)?,"owner":crate::navigation::host_identity(&app)?["host_id"],"package_path":input,"package_sha256":hash,"snapshot":snapshot,"manifest":manifest,"remote_port":profile.remote_port,"probe":{"platform":os,"arch":arch,"checksum":lines[3],"node":lines[4]},"status":"review","created_at":chrono::Utc::now().to_rfc3339(),"expires_at":(chrono::Utc::now()+chrono::Duration::minutes(10)).to_rfc3339()});
        app.store.put(KIND, &profile.id, operation.clone())?;
        return Ok(json!({"operation":public(operation)}));
    }
    let mut record = current.ok_or_else(|| anyhow::anyhow!("尚无远端安装记录"))?;
    ensure!(
        body["operation_id"] == record["id"] && record["profile_digest"] == digest(profile)?,
        "远端配置或安装版本已变化，请刷新核查"
    );
    let token = format!("{}\n", profile.token);
    let operation_key = (
        app.data.clone(),
        profile.id.clone(),
        record["id"].as_str().unwrap_or("").into(),
    );
    ensure!(
        active()
            .lock()
            .map_err(|_| anyhow::anyhow!("安装操作锁不可用"))?
            .insert(operation_key.clone()),
        "同一安装操作正在执行"
    );
    let _active = Guard(operation_key);
    if matches!(
        record["status"].as_str(),
        Some("transferring" | "starting" | "stopping")
    ) {
        record["status"] = json!("unknown");
    }
    if parts == ["model-preview"] || parts == ["copy-model"] || parts == ["model-check"] {
        ensure!(
            record["status"] == "started"
                && record["remote"]["identity"]["host_id"] == profile.expected_host_id
                && !profile.expected_host_id.is_empty(),
            "请先核对并保存本次安装主机UUID的信任，再审核模型复制"
        );
        let source = app.model.lock().await.clone();
        ensure!(source.configured(), "本机尚未配置模型");
        let source_digest = crate::types::sha(&serde_json::to_vec(&source)?);
        let remote: Value = serde_json::from_slice(
            &invoke(
                profile,
                program,
                &model_script(&record, false)?,
                Input::Bytes(token.as_bytes()),
                15,
            )
            .await?,
        )?;
        ensure!(
            remote["protocol"] == 1 && remote["host_id"] == profile.expected_host_id,
            "目标主机身份不符"
        );
        if parts == ["model-check"] {
            ensure!(
                record["model_copy"]["status"] == "unknown",
                "没有待核查的模型复制"
            );
            ensure!(
                remote["transfer_id"] == record["model_copy"]["id"] && remote["configured"] == true,
                "没有匹配的已落盘模型复制收据，请在远端人工核查"
            );
            record["model_copy"]["status"] = json!("copied");
            app.store.put(KIND, &profile.id, record.clone())?;
            return Ok(json!({"operation":public(record)}));
        }
        ensure!(
            remote["configured"] == false && remote["settings_exist"] == false,
            "目标身份不符或已有模型配置，复制不会覆盖"
        );
        if parts == ["model-preview"] {
            ensure!(
                record["model_copy"]["status"] != "unknown",
                "上次模型复制结果未知，须先核查，不能重放"
            );
            record["model_copy"] = json!({"id":crate::types::id("model-copy"),"source_digest":source_digest,"target_host_id":profile.expected_host_id,"summary":{"provider":source.provider,"model":source.model,"base_url":source.base_url,"has_api_key":!source.api_key.is_empty()},"expires_at":(chrono::Utc::now()+chrono::Duration::minutes(5)).to_rfc3339(),"status":"review"});
        } else {
            let preview = &record["model_copy"];
            ensure!(
                body["reviewed"] == true
                    && body["copy_id"] == preview["id"]
                    && preview["status"] == "review"
                    && preview["source_digest"] == source_digest
                    && preview["target_host_id"] == profile.expected_host_id
                    && preview["expires_at"]
                        .as_str()
                        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                        .is_some_and(|t| t > chrono::Utc::now()),
                "模型来源、目标或审核已变化，请重新预览"
            );
            record["model_copy"]["status"] = json!("unknown");
            app.store.put(KIND, &profile.id, record.clone())?;
            let payload = format!(
                "{}{}",
                token,
                json!({"settings":source,"target_host_id":profile.expected_host_id,"transfer_id":record["model_copy"]["id"],"reviewed":true})
            );
            let result: Value = serde_json::from_slice(
                &invoke(
                    profile,
                    program,
                    &model_script(&record, true)?,
                    Input::Bytes(payload.as_bytes()),
                    25,
                )
                .await?,
            )?;
            ensure!(
                result["copied"] == true && result["host_id"] == profile.expected_host_id,
                "模型复制回执身份不符；请人工核对，不要重放"
            );
            record["model_copy"]["status"] = json!("copied");
        }
        app.store.put(KIND, &profile.id, record.clone())?;
        return Ok(json!({"operation":public(record)}));
    }
    if parts == ["resolve"] {
        ensure!(
            body["reviewed"] == true
                && record["status"] == "unknown"
                && !record["last_inspected"].is_null()
                && body["note"]
                    .as_str()
                    .is_some_and(|s| s.trim().chars().count() >= 8 && s.len() <= 2000),
            "须先核查收据，再记录人工确认结果；原操作不会重放"
        );
        record["status"] = json!("abandoned");
        record["resolution_note"] = body["note"].clone();
        app.store.put(KIND, &profile.id, record.clone())?;
        return Ok(json!({"operation":public(record)}));
    }
    let task = async {
        if parts == ["install"] {
            ensure!(
                record["status"] == "review" && body["reviewed"] == true,
                "须审核包版本、SSH目标与安装影响"
            );
            ensure!(
                record["expires_at"]
                    .as_str()
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .is_some_and(|t| t > chrono::Utc::now()),
                "安装审核已过期"
            );
            let path = PathBuf::from(record["snapshot"].as_str().unwrap_or(""));
            ensure!(
                hash_file(&path)? == record["package_sha256"].as_str().unwrap_or(""),
                "受审安装包已变化"
            );
            record["status"] = json!("transferring");
            app.store.put(KIND, &profile.id, record.clone())?;
            invoke(
                profile,
                program,
                &upload_script(&record)?,
                Input::File(&path),
                180,
            )
            .await?;
            record["status"] = json!("starting");
            app.store.put(KIND, &profile.id, record.clone())?;
            let value: Value = serde_json::from_slice(
                &invoke(
                    profile,
                    program,
                    &start_script(&record)?,
                    Input::Bytes(token.as_bytes()),
                    45,
                )
                .await?,
            )?;
            verify_report(&record, &value, profile)?;
            ensure!(
                !value["identity"].is_null() && value["state"] == "started",
                "远端尚未确认启动"
            );
            record["status"] = json!("started");
            record["remote"] = value;
        } else if parts == ["inspect"] {
            record["last_inspected"] = json!(chrono::Utc::now().to_rfc3339());
            let value: Value = serde_json::from_slice(
                &invoke(
                    profile,
                    program,
                    &inspect_script(&record)?,
                    Input::Bytes(token.as_bytes()),
                    15,
                )
                .await?,
            )?;
            verify_report(&record, &value, profile)?;
            record["status"] = json!(if matches!(
                value["state"].as_str(),
                Some("started" | "starting")
            ) && !value["identity"].is_null()
            {
                "started"
            } else if matches!(value["state"].as_str(), Some("exited" | "stopped")) {
                "stopped"
            } else {
                "unknown"
            });
            record["remote"] = value;
        } else if parts == ["stop"] {
            ensure!(
                body["reviewed"] == true
                    && matches!(
                        record["status"].as_str(),
                        Some("started" | "unknown" | "starting" | "stopping")
                    ),
                "请核对这条安装收据后停止"
            );
            record["status"] = json!("stopping");
            app.store.put(KIND, &profile.id, record.clone())?;
            let value: Value = serde_json::from_slice(
                &invoke(
                    profile,
                    program,
                    &stop_script(&record)?,
                    Input::Bytes(token.as_bytes()),
                    30,
                )
                .await?,
            )?;
            verify_report(&record, &value, profile)?;
            ensure!(value["state"] == "stopped", "远端进程尚未结束");
            record["status"] = json!("stopped");
            record["remote"] = value;
        } else {
            anyhow::bail!("不支持的SSH安装操作")
        }
        record["error"] = Value::Null;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    if let Err(error) = task {
        if matches!(
            record["status"].as_str(),
            Some("transferring" | "starting" | "stopping" | "unknown")
        ) || parts == ["inspect"]
        {
            record["status"] = json!("unknown");
            record["error"] = json!(error.to_string());
            app.store.put(KIND, &profile.id, record)?;
        }
        return Err(error);
    }
    app.store.put(KIND, &profile.id, record.clone())?;
    Ok(json!({"operation":public(record)}))
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    fn executable(path: &Path, source: &str) -> Result<()> {
        std::fs::write(path, source)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
        Ok(())
    }
    fn profile() -> Profile {
        Profile {
            id: crate::types::id("remote"),
            name: "fake SSH only".into(),
            transport: "ssh".into(),
            url: String::new(),
            expected_host_id: String::new(),
            token: "synthetic-token-never-in-argv-123456789".into(),
            ssh_host: "synthetic.invalid".into(),
            ssh_user: "fixture".into(),
            ssh_port: 22,
            remote_port: std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port(),
            identity_file: String::new(),
            use_ssh_config: false,
            proxy_jump: String::new(),
        }
    }
    fn bundle(path: &Path, extra: bool) -> Result<()> {
        let node = std::process::Command::new("which").arg("node").output()?;
        ensure!(
            node.status.success(),
            "Node is required for the isolated fake remote"
        );
        let node = String::from_utf8(node.stdout)?.trim().to_owned();
        let build = json!({"name":"codex-workbench","version":env!("CARGO_PKG_VERSION"),"engine":"app-server","app_server":true});
        let runtime = format!(
            "#!/bin/sh\nif [ \"${{1:-}}\" = --build-info ]; then printf '%s\\n' {}; else exec {} \"$(dirname \"$0\")/fixture.cjs\" \"$@\"; fi\n",
            quoted(&build.to_string()),
            quoted(&node)
        );
        let fixture = r#"const http=require('node:http'),fs=require('node:fs'),path=require('node:path');const args=process.argv.slice(2),data=args[args.indexOf('--data')+1],port=Number(args[args.indexOf('--port')+1]);fs.mkdirSync(data,{recursive:true});const identity={host_id:'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa',protocol:1};fs.writeFileSync(path.join(data,'host-identity.json'),JSON.stringify(identity));let transfer;const modelPath=path.join(data,'model-settings.json');const server=http.createServer((req,res)=>{if(req.headers['x-workbench-desktop-token']!==process.env.WORKBENCH_DESKTOP_TOKEN){res.writeHead(401);res.end();return}res.setHeader('content-type','application/json');if(req.url==='/api/host-identity'){res.end(JSON.stringify(identity));return}if(req.url!=='/api/remote-bootstrap/model-settings'){res.writeHead(404);res.end();return}if(req.method==='GET'){res.end(JSON.stringify({...identity,configured:fs.existsSync(modelPath),settings_exist:fs.existsSync(modelPath),transfer_id:transfer}));return}let text='';req.on('data',b=>text+=b);req.on('end',()=>{const body=JSON.parse(text);if(body.target_host_id!==identity.host_id||fs.existsSync(modelPath)){res.writeHead(409);res.end();return}fs.writeFileSync(modelPath,JSON.stringify(body.settings),{mode:0o600,flag:'wx'});transfer=body.transfer_id;res.end(JSON.stringify({host_id:identity.host_id,copied:true}))})});server.listen(port,'127.0.0.1');process.stdin.resume();process.stdin.on('end',()=>server.close(()=>process.exit(0)));"#;
        let mut entries = vec![
            ("codex-workbench", runtime.into_bytes(), true),
            ("fixture.cjs", fixture.as_bytes().to_vec(), false),
            ("web/index.html", b"<h1>fixture</h1>".to_vec(), false),
        ];
        if extra {
            entries.push(("bad.txt", b"not in manifest".to_vec(), false));
        }
        let files = entries
            .iter()
            .filter(|(name, _, _)| *name != "bad.txt")
            .map(|(name, bytes, x)| {
                (
                    name.to_string(),
                    FileRecord {
                        sha256: crate::types::sha(bytes),
                        size: bytes.len() as u64,
                        executable: *x,
                    },
                )
            })
            .collect();
        let manifest = Manifest {
            schema: 1,
            version: env!("CARGO_PKG_VERSION").into(),
            platform: if cfg!(target_os = "macos") {
                "darwin"
            } else {
                "linux"
            }
            .into(),
            arch: if cfg!(target_arch = "aarch64") {
                "arm64"
            } else {
                "x86_64"
            }
            .into(),
            protocol: 1,
            build,
            files,
        };
        entries.push(("manifest.json", serde_json::to_vec(&manifest)?, false));
        let encoder = flate2::write::GzEncoder::new(
            std::fs::File::create(path)?,
            flate2::Compression::default(),
        );
        let mut archive = tar::Builder::new(encoder);
        for (name, bytes, x) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(if x { 0o755 } else { 0o644 });
            header.set_cksum();
            archive.append_data(&mut header, format!("runtime/{name}"), bytes.as_slice())?;
        }
        archive.into_inner()?.finish()?;
        Ok(())
    }
    fn fake_ssh(path: &Path, home: &Path) -> Result<()> {
        executable(
            path,
            &format!(
                r#"#!/bin/sh
set -eu
export HOME={home}
printf '%s\n' "$@" >> "$HOME/ssh-argv"
for last do :; done
/bin/sh -c "$last"
case "$last" in *NEXUS_LAUNCH*) if [ -f "$HOME/hold-return" ]; then touch "$HOME/started-return"; exec sleep 60; fi;; esac
"#,
                home = quoted(home.to_str().unwrap())
            ),
        )
    }
    fn app(temp: &Path) -> Result<Arc<Workbench>> {
        let workspace = temp.join("local-workspace");
        std::fs::create_dir_all(&workspace)?;
        Workbench::open(temp.join("data"), workspace)
    }
    #[test]
    fn tar_manifest_rejects_unlisted_files_and_links() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let good = temp.path().join("good.tar.gz");
        bundle(&good, false)?;
        assert!(validate_package(&good).is_ok());
        let bad = temp.path().join("bad.tar.gz");
        bundle(&bad, true)?;
        assert!(validate_package(&bad).is_err());
        let path = temp.path().join("link.tar.gz");
        let encoder = flate2::write::GzEncoder::new(
            std::fs::File::create(&path)?,
            flate2::Compression::default(),
        );
        let mut archive = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        header.set_link_name("/etc/passwd")?;
        header.set_cksum();
        archive.append_data(&mut header, "runtime/codex-workbench", std::io::empty())?;
        archive.into_inner()?.finish()?;
        assert!(validate_package(&path).is_err());
        Ok(())
    }
    #[tokio::test]
    async fn actual_ssh_scripts_install_inspect_stop_and_copy_secrets_only_over_stdin() -> Result<()>
    {
        let temp = tempfile::tempdir()?;
        let remote = temp.path().join("remote home 'quoted");
        std::fs::create_dir(&remote)?;
        let ssh = temp.path().join("fake-ssh");
        fake_ssh(&ssh, &remote)?;
        let package = temp.path().join("runtime.tar.gz");
        bundle(&package, false)?;
        let app = app(temp.path())?;
        let mut profile = profile();
        let review = handle_with_program(
            app.clone(),
            &profile,
            "POST",
            &["review"],
            &json!({"package_path":package}),
            &ssh,
        )
        .await?;
        let id = review["operation"]["id"].clone();
        assert!(
            handle_with_program(
                app.clone(),
                &profile,
                "POST",
                &["install"],
                &json!({"operation_id":id}),
                &ssh
            )
            .await
            .is_err()
        );
        let request = json!({"operation_id":id,"reviewed":true});
        let mut started = false;
        let result=async {
            let value=handle_with_program(app.clone(),&profile,"POST",&["install"],&request,&ssh).await?;started=true;assert_eq!(value["operation"]["status"],"started");
            assert!(handle_with_program(app.clone(),&profile,"POST",&["install"],&request,&ssh).await.is_err());assert!(guard_profile_change(&app,&profile,None).is_err());
            let mut changed=profile.clone();changed.name="renamed".into();changed.expected_host_id="aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into();assert!(guard_profile_change(&app,&profile,Some(&changed)).is_ok());profile=changed;
            let source=crate::config::ModelSettings::default().updated(json!({"provider":"fixture","model":"existing-model","base_url":"https://provider.invalid/v1","api_key":"synthetic-model-secret-private","protocol":"chat"}))?;*app.model.lock().await=source.clone();
            let preview=handle_with_program(app.clone(),&profile,"POST",&["model-preview"],&request,&ssh).await?;assert!(!preview.to_string().contains(&source.api_key));assert!(preview["operation"]["model_copy"]["source_digest"].is_null());
            let copy_id=preview["operation"]["model_copy"]["id"].clone();app.model.lock().await.model="changed-model".into();assert!(handle_with_program(app.clone(),&profile,"POST",&["copy-model"],&json!({"operation_id":id,"copy_id":copy_id,"reviewed":true}),&ssh).await.is_err());*app.model.lock().await=source.clone();
            let copied=handle_with_program(app.clone(),&profile,"POST",&["copy-model"],&json!({"operation_id":id,"copy_id":copy_id,"reviewed":true}),&ssh).await?;assert_eq!(copied["operation"]["model_copy"]["status"],"copied");
            let local=app.store.entity(KIND,&profile.id)?.unwrap();let suffix=format!(".local/share/nexus-workbench/{}/{}/data/model-settings.json",local["owner"].as_str().unwrap(),profile.id);let stored:Value=serde_json::from_slice(&std::fs::read(remote.join(suffix))?)?;assert_eq!(stored["api_key"],source.api_key);
            assert!(handle_with_program(app.clone(),&profile,"POST",&["model-preview"],&request,&ssh).await.is_err());let argv=std::fs::read_to_string(remote.join("ssh-argv"))?;assert!(!argv.contains(&profile.token)&&!argv.contains(&source.api_key));assert!(argv.contains("StrictHostKeyChecking=yes")&&argv.contains("ForwardAgent=no")&&!argv.lines().any(|v|v=="-N"));
            let inspected=handle_with_program(app.clone(),&profile,"POST",&["inspect"],&request,&ssh).await?;assert_eq!(inspected["operation"]["status"],"started");Ok::<_,anyhow::Error>(())
        }.await;
        if started {
            let stopped =
                handle_with_program(app.clone(), &profile, "POST", &["stop"], &request, &ssh)
                    .await?;
            assert_eq!(stopped["operation"]["status"], "stopped");
        }
        result
    }
    #[tokio::test]
    async fn cancelled_ssh_is_unknown_and_same_receipt_recovers_without_reinstall() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let remote = temp.path().join("remote");
        std::fs::create_dir(&remote)?;
        let ssh = temp.path().join("ssh");
        fake_ssh(&ssh, &remote)?;
        let package = temp.path().join("runtime.tar.gz");
        bundle(&package, false)?;
        let app = app(temp.path())?;
        let profile = profile();
        let reviewed = handle_with_program(
            app.clone(),
            &profile,
            "POST",
            &["review"],
            &json!({"package_path":package}),
            &ssh,
        )
        .await?;
        let id = reviewed["operation"]["id"].clone();
        let request = json!({"operation_id":id,"reviewed":true});
        std::fs::write(remote.join("hold-return"), b"fixture")?;
        let task = {
            let app = app.clone();
            let profile = profile.clone();
            let ssh = ssh.clone();
            let request = request.clone();
            tokio::spawn(async move {
                handle_with_program(app, &profile, "POST", &["install"], &request, &ssh).await
            })
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !remote.join("started-return").exists() && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
        if !remote.join("started-return").exists() {
            task.abort();
            anyhow::bail!("fake remote did not reach its held SSH reply")
        }
        task.abort();
        let _ = task.await;
        std::fs::remove_file(remote.join("hold-return"))?;
        let current =
            handle_with_program(app.clone(), &profile, "GET", &[], &Value::Null, &ssh).await?;
        assert_eq!(current["operation"]["status"], "unknown");
        assert!(
            handle_with_program(app.clone(), &profile, "POST", &["install"], &request, &ssh)
                .await
                .is_err()
        );
        let recovered =
            handle_with_program(app.clone(), &profile, "POST", &["inspect"], &request, &ssh)
                .await?;
        assert_eq!(recovered["operation"]["id"], id);
        assert_eq!(recovered["operation"]["status"], "started");
        let stopped =
            handle_with_program(app.clone(), &profile, "POST", &["stop"], &request, &ssh).await?;
        assert_eq!(stopped["operation"]["status"], "stopped");
        Ok(())
    }
    #[tokio::test]
    async fn receiving_copy_is_pinned_no_override_and_private() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let app = app(temp.path())?;
        let host = crate::navigation::host_identity(&app)?;
        let source = json!({"provider":"fixture","model":"m","base_url":"https://provider.invalid/v1","api_key":"synthetic-key","protocol":"chat"});
        let mut body = json!({"target_host_id":"wrong","transfer_id":"model-copy-fixture","reviewed":true,"settings":source});
        assert!(model_transfer(app.clone(), "POST", &body).await.is_err());
        body["target_host_id"] = host["host_id"].clone();
        let copied = model_transfer(app.clone(), "POST", &body).await?;
        assert!(!copied.to_string().contains("synthetic-key"));
        assert!(model_transfer(app.clone(), "POST", &body).await.is_err());
        let status = model_transfer(app.clone(), "GET", &Value::Null).await?;
        assert_eq!(status["transfer_id"], body["transfer_id"]);
        assert!(!status.to_string().contains("digest"));
        assert_eq!(
            std::fs::metadata(app.data.join("model-settings.json"))?
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        app.model.lock().await.model = "changed".into();
        assert!(model_transfer(app, "GET", &Value::Null).await?["transfer_id"].is_null());
        Ok(())
    }
}
