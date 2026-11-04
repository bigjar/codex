//! Explicit Git-object acquisition. No checkout, hooks, credential helper or scripts.
#[cfg(all(test, unix))]
#[path = "plugin_git_tests.rs"]
mod tests;
use crate::{
    Workbench,
    types::{id, sha},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
struct OwnedGit(tokio::process::Child);
impl Drop for OwnedGit {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0.id() {
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
            }
        }
        let _ = self.0.start_kill();
    }
}
async fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let stdout = root.join("command.stdout");
    let stderr = root.join("command.stderr");
    let out = std::fs::File::create(&stdout)?;
    let err = std::fs::File::create(&stderr)?;
    let mut cmd = tokio::process::Command::new("/usr/bin/git");
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "/usr/bin/false")
        .env("GIT_SSH_COMMAND", "/usr/bin/false")
        .env("GIT_ALLOW_PROTOCOL", "https:http")
        .arg("-c")
        .arg("credential.helper=")
        .arg("-c")
        .arg("core.hooksPath=/dev/null")
        .arg("-c")
        .arg("core.fsmonitor=false")
        .arg("-c")
        .arg("protocol.file.allow=never")
        .arg("-c")
        .arg("http.followRedirects=false")
        .arg("-c")
        .arg("http.maxRequests=1")
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .kill_on_drop(true);
    #[cfg(unix)]
    unsafe {
        cmd.pre_exec(|| {
            let limit = libc::rlimit {
                rlim_cur: 64 * 1024 * 1024,
                rlim_max: 64 * 1024 * 1024,
            };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::setpgid(0, 0);
            Ok(())
        });
    }
    let mut child = OwnedGit(cmd.spawn()?);
    let result = tokio::time::timeout(std::time::Duration::from_secs(30), child.0.wait()).await;
    let status = match result {
        Ok(status) => status?,
        Err(_) => {
            #[cfg(unix)]
            if let Some(pid) = child.0.id() {
                unsafe {
                    libc::kill(-(pid as i32), libc::SIGKILL);
                }
            }
            let _ = child.0.kill().await;
            let _ = child.0.wait().await;
            anyhow::bail!("Git读取超过30秒，已停止；不会自动重试")
        }
    };
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(&stdout)?
        .take(64_001)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 64000, "Git输出超过64KB");
    ensure!(status.success(), "Git对象读取失败：{}", {
        let mut text = String::new();
        std::fs::File::open(&stderr)?
            .take(4000)
            .read_to_string(&mut text)?;
        text
    });
    Ok(bytes)
}
pub async fn acquire(app: &Workbench, descriptor: &Value) -> Result<(url::Url, Vec<u8>, Value)> {
    let url = crate::integrations::validate_service(descriptor["url"].as_str().unwrap_or(""))?;
    ensure!(
        url.query().is_none() && url.fragment().is_none(),
        "Git来源不接受query/fragment"
    );
    let reference = descriptor["sha"]
        .as_str()
        .or_else(|| descriptor["ref"].as_str())
        .unwrap_or("HEAD");
    ensure!(
        !reference.is_empty()
            && reference.len() <= 200
            && !reference.starts_with('-')
            && !reference.contains(['\0', '\r', '\n', ' ', ':', '\\']),
        "Git引用无效"
    );
    let base = app.data.join("plugin-git");
    std::fs::create_dir_all(&base)?;
    let root = base.join(id("read"));
    std::fs::create_dir(&root)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))?;
    }
    let _scratch = Scratch(root.clone());
    git(&root, &["init", "--bare", "objects.git"]).await?;
    git(
        &root,
        &[
            "--git-dir=objects.git",
            "fetch",
            "--no-tags",
            "--depth=1",
            "--",
            url.as_str(),
            reference,
        ],
    )
    .await?;
    let commit = String::from_utf8(
        git(
            &root,
            &[
                "--git-dir=objects.git",
                "rev-parse",
                "--verify",
                "FETCH_HEAD^{commit}",
            ],
        )
        .await?,
    )?
    .trim()
    .to_owned();
    ensure!(
        commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()),
        "Git提交身份无效"
    );
    if descriptor["sha"].as_str().is_some_and(|s| s.len() == 40) {
        ensure!(descriptor["sha"] == commit, "获取的提交与固定SHA不符");
    }
    git(
        &root,
        &[
            "--git-dir=objects.git",
            "fsck",
            "--no-reflogs",
            "--full",
            "--no-dangling",
        ],
    )
    .await?;
    let path = descriptor["path"]
        .as_str()
        .unwrap_or(".")
        .trim_start_matches("./");
    ensure!(
        path.len() <= 500
            && !path.contains(['\0', '\\', ':'])
            && !Path::new(path).is_absolute()
            && Path::new(path).components().all(|c| matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )),
        "Git插件子路径无效"
    );
    let tree = if path.is_empty() || path == "." {
        format!("{commit}^{{tree}}")
    } else {
        format!("{commit}:{path}")
    };
    let tree_id = String::from_utf8(
        git(
            &root,
            &["--git-dir=objects.git", "rev-parse", "--verify", &tree],
        )
        .await?,
    )?
    .trim()
    .to_owned();
    ensure!(
        String::from_utf8(
            git(
                &root,
                &["--git-dir=objects.git", "cat-file", "-t", &tree_id]
            )
            .await?
        )?
        .trim()
            == "tree",
        "插件子路径不是Git目录"
    );
    git(
        &root,
        &[
            "--git-dir=objects.git",
            "archive",
            "--format=tar.gz",
            // Use an absolute date; archive parses @0 as a relative date on shipped Git.
            "--mtime=1970-01-01T00:00:00Z",
            "--output=plugin.tgz",
            &tree_id,
        ],
    )
    .await?;
    let archive = root.join("plugin.tgz");
    ensure!(
        std::fs::metadata(&archive)?.len() <= 5_000_000,
        "Git插件压缩包超过5MB"
    );
    let bytes = std::fs::read(archive)?;
    Ok((
        url,
        bytes.clone(),
        json!({"kind":"git_objects","ref":reference,"commit":commit,"tree":tree_id,"git_commit_verified":true,"git_subdirectory_applied":true,"archive_sha256":sha(&bytes),"scripts_executed":false,"notice":"由Git验证对象并导出固定提交；不等同作者签名或来源信任。"}),
    ))
}
