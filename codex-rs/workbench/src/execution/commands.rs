//! Official process/sandbox execution with Workbench policy inputs.
use crate::runtime::RunContext;
#[cfg(feature = "app-server")]
use crate::types::Permission;
use anyhow::Result;
#[cfg(feature = "app-server")]
use anyhow::ensure;
use serde_json::Value;
#[cfg(feature = "app-server")]
use serde_json::json;
#[cfg(feature = "app-server")]
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct CommandOutcomeUnknown(pub i32);

impl std::fmt::Display for CommandOutcomeUnknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "命令被信号 {} 终止，副作用需核对", self.0)
    }
}
impl std::error::Error for CommandOutcomeUnknown {}

#[cfg(feature = "app-server")]
pub fn kernel_permissions(ctx: &RunContext) -> Result<codex_core_api::PermissionProfile> {
    let grants = ctx.app.runtime.permissions.snapshot(ctx)?;
    permissions_snapshot(ctx, &grants, None)
}
#[cfg(feature = "app-server")]
fn permissions_snapshot(
    ctx: &RunContext,
    grants: &crate::permissions::Snapshot,
    scratch: Option<&std::path::Path>,
) -> Result<codex_core_api::PermissionProfile> {
    scoped_permissions_roots(
        &ctx.root,
        &ctx.app.data,
        std::path::Path::new(&ctx.request.workspace_source),
        ctx.request.permission_mode,
        &crate::workspace::project_roots::scoped(&ctx.app, &ctx.request.workspace_id, &ctx.root)?
            .into_iter()
            .skip(1)
            .map(|f| f.path)
            .collect::<Vec<_>>(),
        grants,
        scratch,
    )
}
#[cfg(feature = "app-server")]
pub fn scoped_permissions(
    root: &std::path::Path,
    data: &std::path::Path,
    source: &std::path::Path,
    mode: Permission,
) -> Result<codex_core_api::PermissionProfile> {
    scoped_permissions_roots(root, data, source, mode, &[], &Default::default(), None)
}
#[cfg(feature = "app-server")]
fn scoped_permissions_roots(
    root: &std::path::Path,
    data: &std::path::Path,
    source: &std::path::Path,
    mode: Permission,
    additional: &[PathBuf],
    snapshot: &crate::permissions::Snapshot,
    scratch: Option<&std::path::Path>,
) -> Result<codex_core_api::PermissionProfile> {
    use codex_core_api::{AbsolutePathBuf, PermissionProfile};
    use codex_protocol::permissions::{
        FileSystemAccessMode, FileSystemPath, FileSystemSandboxEntry, NetworkSandboxPolicy,
    };
    if mode == Permission::FullAccess {
        return Ok(PermissionProfile::Disabled);
    }
    let mut entries = Vec::new();
    if let Some(dir) = scratch {
        entries.push(FileSystemSandboxEntry::new(
            FileSystemPath::Path {
                path: AbsolutePathBuf::from_absolute_path(dir)?.into(),
            },
            FileSystemAccessMode::Write,
        ));
    }
    let grants = &snapshot.paths;
    for grant in grants {
        entries.push(FileSystemSandboxEntry::new(
            FileSystemPath::Path {
                path: AbsolutePathBuf::from_absolute_path(&grant.path)?.into(),
            },
            if grant.write {
                FileSystemAccessMode::Write
            } else {
                FileSystemAccessMode::Read
            },
        ));
    }
    let additional = additional
        .iter()
        .chain(grants.iter().map(|grant| &grant.path))
        .collect::<Vec<_>>();
    for path in [
        "/System",
        "/usr",
        "/bin",
        "/sbin",
        "/Library",
        "/dev",
        "/private/var/db",
        // macOS /bin/sh reads a symlink here. Keep its directory so the
        // sandbox normalizer does not collapse the grant to /bin/bash.
        "/private/var/select",
        "/opt/homebrew",
        "/lib",
        "/lib64",
        "/etc/ld.so.cache",
        "/etc/ld.so.conf",
        "/etc/nsswitch.conf",
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/services",
        "/etc/protocols",
        "/etc/ssl/openssl.cnf",
        "/etc/ssl/cert.pem",
        "/etc/ssl/certs",
        "/etc/passwd",
        "/etc/group",
    ] {
        if std::path::Path::new(path).exists() {
            entries.push(FileSystemSandboxEntry::new(
                FileSystemPath::Path {
                    path: AbsolutePathBuf::from_absolute_path(path)?.into(),
                },
                FileSystemAccessMode::Read,
            ));
        }
    }
    entries.push(FileSystemSandboxEntry::new(
        FileSystemPath::Path {
            path: AbsolutePathBuf::from_absolute_path(root)?.into(),
        },
        if mode == Permission::ReadOnly {
            FileSystemAccessMode::Read
        } else {
            FileSystemAccessMode::Write
        },
    ));
    for folder in &additional {
        if !grants.iter().any(|grant| grant.path == **folder) {
            entries.push(FileSystemSandboxEntry::new(
                FileSystemPath::Path {
                    path: AbsolutePathBuf::from_absolute_path(folder)?.into(),
                },
                if mode == Permission::ReadOnly {
                    FileSystemAccessMode::Read
                } else {
                    FileSystemAccessMode::Write
                },
            ));
        }
        entries.push(FileSystemSandboxEntry::new(
            FileSystemPath::Path {
                path: AbsolutePathBuf::from_absolute_path(folder.join(".git"))?.into(),
            },
            FileSystemAccessMode::Read,
        ));
    }
    if let Some(home) = std::env::var_os("HOME") {
        for relative in [
            ".rustup/toolchains",
            ".rustup/settings.toml",
            ".cargo/bin",
            ".cargo/registry",
            ".cargo/git",
            ".nvm/versions/node",
        ] {
            let path = PathBuf::from(&home).join(relative);
            if path.exists() {
                entries.push(FileSystemSandboxEntry::new(
                    FileSystemPath::Path {
                        path: AbsolutePathBuf::from_absolute_path(path)?.into(),
                    },
                    FileSystemAccessMode::Read,
                ));
            }
        }
    }
    entries.push(FileSystemSandboxEntry::new(
        FileSystemPath::Path {
            path: AbsolutePathBuf::from_absolute_path(root.join(".git"))?.into(),
        },
        FileSystemAccessMode::Read,
    ));
    let mut fs = codex_protocol::permissions::FileSystemSandboxPolicy::restricted(entries);
    let mut protected = vec![
        root.join(".env"),
        root.join(".agent-state"),
        root.join(".agent-project.json"),
        root.join(".codex/environments"),
    ];
    for folder in &additional {
        for name in [
            ".env",
            ".agent-state",
            ".agent-tmp",
            ".agent-project.json",
            ".codex/environments",
        ] {
            protected.push(folder.join(name));
        }
    }
    if root.starts_with(data.join("worktrees")) {
        for name in [
            "kernel-home",
            "model-settings.json",
            "workbench.sqlite",
            "workbench.sqlite-wal",
            "workbench.sqlite-shm",
            "worker.lock",
        ] {
            protected.push(data.join(name));
        }
    } else {
        protected.push(data.to_path_buf());
    }
    if root.join(".git").is_file() {
        let source = PathBuf::from(&source).join(".git");
        if source.is_dir() {
            fs.entries.push(FileSystemSandboxEntry::new(
                FileSystemPath::Path {
                    path: AbsolutePathBuf::from_absolute_path(source)?.into(),
                },
                FileSystemAccessMode::Read,
            ));
        }
    }
    for path in protected {
        fs.entries.push(FileSystemSandboxEntry::new(
            FileSystemPath::Path {
                path: AbsolutePathBuf::from_absolute_path(path)?.into(),
            },
            FileSystemAccessMode::Deny,
        ));
    }
    fs.entries.push(FileSystemSandboxEntry::new(
        FileSystemPath::GlobPattern {
            pattern: format!("{}/**/.env*", root.display()),
        },
        FileSystemAccessMode::Deny,
    ));
    for folder in &additional {
        fs.entries.push(FileSystemSandboxEntry::new(
            FileSystemPath::GlobPattern {
                pattern: format!("{}/**/.env*", folder.display()),
            },
            FileSystemAccessMode::Deny,
        ));
    }
    Ok(PermissionProfile::from_runtime_permissions(
        &fs,
        if snapshot.network {
            NetworkSandboxPolicy::Enabled
        } else {
            NetworkSandboxPolicy::Restricted
        },
    ))
}
#[cfg(feature = "app-server")]
pub async fn execute_command_options(
    ctx: Arc<RunContext>,
    command: &str,
    seconds: u64,
    cancel: tokio_util::sync::CancellationToken,
    job: Option<Arc<crate::processes::Job>>,
) -> Result<Value> {
    let elevated = job.as_ref().is_some_and(|job| job.elevated);
    execute_command_authorized(ctx, command, seconds, cancel, job, elevated).await
}
#[cfg(feature = "app-server")]
pub(crate) async fn execute_command_authorized(
    ctx: Arc<RunContext>,
    command: &str,
    seconds: u64,
    cancel: tokio_util::sync::CancellationToken,
    job: Option<Arc<crate::processes::Job>>,
    elevated: bool,
) -> Result<Value> {
    execute_command_inner(ctx, command, seconds, cancel, job, None, elevated).await
}
#[cfg(feature = "app-server")]
pub(crate) async fn execute_command_input(
    ctx: Arc<RunContext>,
    command: &str,
    seconds: u64,
    cancel: tokio_util::sync::CancellationToken,
    job: Option<Arc<crate::processes::Job>>,
    stdin: Option<&str>,
) -> Result<Value> {
    execute_command_inner(ctx, command, seconds, cancel, job, stdin, false).await
}
#[cfg(feature = "app-server")]
async fn execute_command_inner(
    ctx: Arc<RunContext>,
    command: &str,
    seconds: u64,
    cancel: tokio_util::sync::CancellationToken,
    job: Option<Arc<crate::processes::Job>>,
    stdin: Option<&str>,
    elevated: bool,
) -> Result<Value> {
    use codex_core::exec::{ExecCapturePolicy, ExecExpiration, ExecParams};
    let root = codex_core_api::AbsolutePathBuf::from_absolute_path(&ctx.root)?;
    let mut env: std::collections::HashMap<String, String> = std::env::vars()
        .filter(|(name, _)| {
            let name = name.to_ascii_uppercase();
            // Git's injected -c settings are a counted key/value array. Dropping
            // only the keys breaks all Git invocations and exposes orphan values.
            !matches!(name.as_str(), "GIT_CONFIG_COUNT" | "GIT_CONFIG_PARAMETERS")
                && !name.starts_with("GIT_CONFIG_VALUE_")
                && !["KEY", "TOKEN", "SECRET", "PASSWORD", "CREDENTIAL"]
                    .iter()
                    .any(|part| name.contains(part))
        })
        .collect();
    // Keep temporary test drivers and interpreter caches out of the user's patch,
    // including when the host is terminated before destructors can run.
    let mut temporary = tempfile::Builder::new();
    temporary.prefix("nexus-command-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temporary.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let temp_dir = temporary.tempdir()?;
    let scratch = temp_dir.path().canonicalize()?;
    env.insert("TMPDIR".into(), scratch.to_string_lossy().into());
    if ctx.request.permission_mode != Permission::FullAccess && !elevated {
        env.entry("PYTHONDONTWRITEBYTECODE".into())
            .or_insert_with(|| "1".into());
    }
    env.insert("GIT_OPTIONAL_LOCKS".into(), "0".into());
    let argv = if let Some(input) = stdin {
        ensure!(input.len() <= 64000, "Hook标准输入超过64 KB");
        let input_path = scratch.join("stdin.json");
        std::fs::write(&input_path, input)?;
        let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
        vec![
            "/bin/sh".into(),
            "-c".into(),
            format!(
                "exec /bin/sh -c {} < {}",
                quote(command),
                quote(&input_path.to_string_lossy())
            ),
        ]
    } else {
        vec!["/bin/sh".into(), "-c".into(), command.into()]
    };
    ensure!(!argv.is_empty(), "命令为空");
    let params = ExecParams {
        command: argv,
        cwd: root.clone(),
        expiration: ExecExpiration::TimeoutOrCancellation {
            timeout: std::time::Duration::from_secs(seconds.min(1800)),
            cancellation: cancel.clone(),
        },
        capture_policy: ExecCapturePolicy::ShellTool,
        env,
        network: None,
        network_environment_id: None,
        sandbox_permissions: codex_core::sandboxing::SandboxPermissions::UseDefault,
        windows_sandbox_level: codex_protocol::config_types::WindowsSandboxLevel::RestrictedToken,
        justification: None,
        arg0: None,
    };
    let (tx, rx) = async_channel::bounded(100);
    let pump = job.clone().map(|job| {
        tokio::spawn(async move {
            while let Ok(event) = rx.recv().await {
                let codex_protocol::protocol::Event { msg, .. } = event;
                if let codex_protocol::protocol::EventMsg::ExecCommandOutputDelta(delta) = msg {
                    let text = String::from_utf8_lossy(&delta.chunk);
                    let mut output = job.output.lock().await;
                    if output.len() < 400000 {
                        output.push_str(&text);
                    }
                }
            }
        })
    });
    let stream = pump.as_ref().map(|_| codex_core::exec::StdoutStream {
        sub_id: ctx.rid.clone(),
        call_id: crate::types::id("process"),
        tx_event: tx.clone(),
    });
    drop(tx);
    // Foreground commands and managed jobs use the same official request
    // transformation, OS sandbox selection and process-group executor.
    let grants = ctx.app.runtime.permissions.snapshot(&ctx)?;
    let execution_cancel = cancel.child_token();
    let mut watchers = Vec::new();
    for revoked in &grants.cancellation {
        let revoked = revoked.clone();
        let execution_cancel = execution_cancel.clone();
        watchers.push(tokio::spawn(async move {
            revoked.cancelled().await;
            execution_cancel.cancel();
        }));
    }
    struct Watchers(Vec<tokio::task::JoinHandle<()>>);
    impl Drop for Watchers {
        fn drop(&mut self) {
            for task in &self.0 {
                task.abort();
            }
        }
    }
    let _watchers = Watchers(watchers);
    let mut params = params;
    params.expiration = ExecExpiration::TimeoutOrCancellation {
        timeout: std::time::Duration::from_secs(seconds.min(1800)),
        cancellation: execution_cancel,
    };
    let result: Result<_> = async {
        let permission = if elevated {
            codex_core_api::PermissionProfile::Disabled
        } else {
            permissions_snapshot(&ctx, &grants, Some(&scratch))?
        };
        if ctx.request.permission_mode != Permission::FullAccess
            && !elevated
            && !params.env.contains_key("GIT_CONFIG_GLOBAL")
            && let Some(home) = params.env.get("HOME").map(PathBuf::from)
        {
            // Git fails before reading repository settings if the sandbox rejects
            // its default user config. Preserve any explicitly readable config.
            let fs = permission.file_system_sandbox_policy();
            if !fs.can_read_local_path_with_cwd(&home.join(".gitconfig"), &ctx.root) {
                let xdg = params
                    .env
                    .get("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join(".config"))
                    .join("git/config");
                let global = if fs.can_read_local_path_with_cwd(&xdg, &ctx.root) {
                    xdg
                } else {
                    PathBuf::from("/dev/null")
                };
                params
                    .env
                    .insert("GIT_CONFIG_GLOBAL".into(), global.to_string_lossy().into());
            }
        }
        #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
        let mut request = codex_core::exec::build_exec_request(
            params,
            &permission,
            &root,
            &[root.clone().into()],
            &None,
            &Some(std::env::current_exe()?),
            codex_sandboxing::SandboxType::WindowsRestrictedToken,
            false,
        )
        .await?;
        #[cfg(target_os = "macos")]
        if ctx.request.permission_mode != Permission::FullAccess && !elevated {
            macos_profile(
                &mut request.command,
                &ctx.root,
                &permission,
                job.as_ref().and_then(|j| j.port),
            )?;
        }
        use codex_protocol::error::{CodexErrorDetails, SandboxErr};
        match codex_core::sandboxing::execute_env(request, stream).await {
            Ok(output) => Ok(output),
            // Official timeouts carry the captured output in an error. Keep
            // it as evidence and feed timed_out to the host unknown rules.
            Err(error) => match error.details() {
                CodexErrorDetails::Sandbox(SandboxErr::Timeout { output }) => {
                    Ok(output.as_ref().clone())
                }
                CodexErrorDetails::Sandbox(SandboxErr::Signal(signal)) => {
                    Err(CommandOutcomeUnknown(*signal).into())
                }
                _ => Err(error.into()),
            },
        }
    }
    .await;
    if let Some(pump) = pump {
        let _ = pump.await;
    }
    let result = result?;
    Ok(
        json!({"command":command,"exit_code":result.exit_code,"stdout":result.stdout.text,"stderr":result.stderr.text,"outcome_unknown":result.timed_out || cancel.is_cancelled()}),
    )
}

#[cfg(all(feature = "app-server", target_os = "macos"))]
pub(crate) fn macos_profile(
    command: &mut [String],
    root: &std::path::Path,
    permission: &codex_core_api::PermissionProfile,
    port: Option<u16>,
) -> Result<()> {
    let index = command
        .iter()
        .position(|part| part == "-p")
        .ok_or_else(|| anyhow::anyhow!("没有可用的命令沙箱"))?;
    let profile = command
        .get_mut(index + 1)
        .ok_or_else(|| anyhow::anyhow!("沙箱策略缺失"))?;
    // dyld needs the root inode; path resolution needs ancestor metadata only.
    // No file data, directory contents, writes or descendant grants are added.
    profile.push_str("\n(allow file-read* file-test-existence (literal \"/\"))\n");
    let roots = permission
        .file_system_sandbox_policy()
        .get_readable_roots_with_cwd(root);
    // macOS path aliases need the symlink inode itself, never their children.
    for alias in ["/var", "/tmp", "/etc"] {
        if std::fs::symlink_metadata(alias).is_ok_and(|m| m.file_type().is_symlink())
            && std::fs::canonicalize(alias)
                .is_ok_and(|target| roots.iter().any(|r| r.as_path().starts_with(&target)))
        {
            profile.push_str(&format!(
                "\n(allow file-read* file-test-existence (literal {}))\n",
                serde_json::to_string(alias)?
            ));
        }
    }
    let parents: std::collections::BTreeSet<_> = roots
        .iter()
        .flat_map(|r| r.as_path().ancestors().skip(1))
        .collect();
    for parent in parents {
        let literal = serde_json::to_string(
            parent
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("工作目录不是 UTF-8"))?,
        )?;
        profile.push_str(&format!(
            "\n(allow file-read-metadata file-test-existence (literal {literal}))\n"
        ));
    }
    if let Some(port) = port {
        profile.push_str(&format!("\n(allow network-bind (local ip \"localhost:{port}\"))\n(allow network-inbound (local ip \"localhost:{port}\"))\n"));
    }
    Ok(())
}
#[cfg(not(feature = "app-server"))]
pub(crate) async fn execute_command_authorized(
    _: Arc<RunContext>,
    _: &str,
    _: u64,
    _: tokio_util::sync::CancellationToken,
    _: Option<Arc<crate::processes::Job>>,
    _: bool,
) -> Result<Value> {
    anyhow::bail!("当前构建未启用官方执行器")
}
#[cfg(not(feature = "app-server"))]
pub async fn execute_command_options(
    _: Arc<RunContext>,
    _: &str,
    _: u64,
    _: tokio_util::sync::CancellationToken,
    _: Option<Arc<crate::processes::Job>>,
) -> Result<Value> {
    anyhow::bail!("此构建未包含沙箱执行器")
}
#[cfg(not(feature = "app-server"))]
pub(crate) async fn execute_command_input(
    _: Arc<RunContext>,
    _: &str,
    _: u64,
    _: tokio_util::sync::CancellationToken,
    _: Option<Arc<crate::processes::Job>>,
    _: Option<&str>,
) -> Result<Value> {
    anyhow::bail!("此构建未包含沙箱执行器")
}
