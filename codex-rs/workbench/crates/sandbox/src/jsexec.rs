//! Operator-selected executable identity. Never set by HTTP/model arguments.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
};
pub const INSTALLED_HOST: &str =
    "/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex-code-mode-host";
pub const INSTALLED_SHA256: &str =
    "cbbedc8b9792f4d4dbbc62132194b6aec7b42f91832ac77610f3f880d50c6321";
pub struct TrustedHost {
    pub path: PathBuf,
    pub digest: String,
    pub kind: &'static str,
}
pub fn verify(path: &Path, digest: &str, official: bool) -> Result<()> {
    ensure!(path.is_absolute(), "JS宿主须为绝对路径");
    ensure!(
        digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "JS宿主缺少可信SHA256；显式配置须同时设置WORKBENCH_JS_HOST_SHA256"
    );
    let mut cursor = PathBuf::new();
    for component in path.components() {
        cursor.push(component);
        let metadata = std::fs::symlink_metadata(&cursor).context("JS宿主未安装或路径不可用")?;
        ensure!(
            !metadata.file_type().is_symlink(),
            "JS宿主路径不能包含软链接"
        );
    }
    let metadata = std::fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file() && metadata.len() <= 256_000_000,
        "JS宿主不是有限普通文件"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.mode() & 0o022 == 0 && metadata.mode() & 0o111 != 0,
            "JS宿主必须可执行且不能被组/其他用户写入"
        );
        ensure!(
            metadata.uid() == 0 || metadata.uid() == unsafe { libc::geteuid() },
            "JS宿主所有者不可信"
        );
    }
    let mut input = std::fs::OpenOptions::new();
    input.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        input.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = input.open(path)?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic)?;
    ensure!(
        matches!(
            magic,
            [0x7f, b'E', b'L', b'F']
                | [0xcf, 0xfa, 0xed, 0xfe]
                | [0xfe, 0xed, 0xfa, 0xcf]
                | [0xca, 0xfe, 0xba, 0xbe]
                | [0xbe, 0xba, 0xfe, 0xca]
        ) || magic.starts_with(b"MZ"),
        "JS宿主必须为预先核对的原生可执行制品"
    );
    let mut hash = Sha256::new();
    hash.update(magic);
    let mut buffer = [0u8; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    ensure!(
        format!("{:x}", hash.finalize()).eq_ignore_ascii_case(digest),
        "JS宿主SHA256已变化；拒绝执行，请重新核对制品"
    );
    if official {
        ensure!(
            path == Path::new(INSTALLED_HOST),
            "默认官方JS宿主路径不一致"
        );
        #[cfg(target_os = "macos")]
        {
            let status = std::process::Command::new("/usr/bin/codesign")
                .args(["--verify", "--strict"])
                .arg(path)
                .output()?;
            ensure!(status.status.success(), "官方JS宿主签名验证失败");
            let info = std::process::Command::new("/usr/bin/codesign")
                .args(["-d", "--verbose=4"])
                .arg(path)
                .output()?;
            let text = String::from_utf8_lossy(&info.stderr);
            ensure!(
                info.status.success()
                    && text.lines().any(|line| line == "TeamIdentifier=2DC432GLL2")
                    && text.lines().any(|line| line
                        == "Authority=Developer ID Application: OpenAI OpCo, LLC (2DC432GLL2)"),
                "官方JS宿主Developer ID/Team不匹配"
            );
        }
        #[cfg(not(target_os = "macos"))]
        anyhow::bail!("此官方已安装JS宿主仅支持macOS");
    }
    Ok(())
}
impl TrustedHost {
    pub fn from_path(path: PathBuf, expected: Option<String>) -> Result<Self> {
        let official = path == Path::new(INSTALLED_HOST) && expected.is_none();
        let digest = if official {
            INSTALLED_SHA256.into()
        } else {
            expected.context("显式JS宿主必须配置预先核对的WORKBENCH_JS_HOST_SHA256")?
        };
        verify(&path, &digest, official)?;
        Ok(Self {
            path,
            digest,
            kind: if official {
                "installed-official"
            } else {
                "operator-pinned"
            },
        })
    }
    pub fn selected() -> Result<Self> {
        if let Some(path) = std::env::var_os("WORKBENCH_JS_HOST") {
            return Self::from_path(path.into(), std::env::var("WORKBENCH_JS_HOST_SHA256").ok());
        }
        #[cfg(feature = "bundled-js-host")]
        {
            let executable = std::env::current_exe()?;
            let directory = executable.parent().context("JS宿主目录无效")?;
            let path = directory.join(if cfg!(windows) {
                "codex-workbench-js-host.exe"
            } else {
                "codex-workbench-js-host"
            });
            if path.exists() {
                let receipt: serde_json::Value = serde_json::from_slice(
                    &std::fs::read(directory.join("build-manifest.json"))
                        .or_else(|_| std::fs::read(directory.join("build-receipt.json")))
                        .context("自建JS宿主缺少构建回执")?,
                )?;
                let digest = receipt["artifacts"]["jsHostSha256"]
                    .as_str()
                    .context("自建JS宿主缺少SHA256回执")?
                    .to_owned();
                let mut trusted = Self::from_path(path, Some(digest))?;
                trusted.kind = "selfbuilt-bundled";
                return Ok(trusted);
            }
        }
        Self::from_path(INSTALLED_HOST.into(), None)
    }
    pub fn recheck(&self) -> Result<()> {
        verify(&self.path, &self.digest, self.kind == "installed-official")
    }
}
