//! Narrow macOS seatbelt policy. Native REPL contexts are not security boundaries.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
};
#[derive(Clone)]
pub struct Program {
    pub path: PathBuf,
    pub root: PathBuf,
    pub sha256: String,
}
impl Program {
    pub fn verify(path: PathBuf, expected: String) -> Result<Self> {
        ensure!(
            cfg!(target_os = "macos"),
            "node_repl没有此平台的已验证OS沙箱；拒绝无沙箱降级"
        );
        ensure!(
            Path::new("/usr/bin/sandbox-exec").is_file(),
            "缺少macOS sandbox-exec"
        );
        ensure!(
            path.is_absolute()
                && expected.len() == 64
                && expected.bytes().all(|b| b.is_ascii_hexdigit()),
            "Node运行库须为本机operator配置的绝对路径和SHA256"
        );
        let metadata = std::fs::symlink_metadata(&path)?;
        ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "Node宿主须为普通非软链接可执行文件"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(
                metadata.mode() & 0o022 == 0 && metadata.mode() & 0o111 != 0,
                "Node宿主不可被组/其他用户写入"
            );
            ensure!(
                metadata.uid() == 0 || metadata.uid() == unsafe { libc::geteuid() },
                "Node宿主所有者不可信"
            );
        }
        let mut file = std::fs::File::open(&path)?;
        let mut magic = [0; 4];
        file.read_exact(&mut magic)?;
        ensure!(
            matches!(
                magic,
                [0xcf, 0xfa, 0xed, 0xfe]
                    | [0xfe, 0xed, 0xfa, 0xcf]
                    | [0xca, 0xfe, 0xba, 0xbe]
                    | [0xbe, 0xba, 0xfe, 0xca]
            ),
            "Node宿主须为已核对的原生Mach-O制品"
        );
        let mut hash = Sha256::new();
        hash.update(magic);
        let mut buffer = [0; 65536];
        loop {
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
        }
        let digest = format!("{:x}", hash.finalize());
        ensure!(
            digest.eq_ignore_ascii_case(&expected),
            "Node宿主SHA256变化，拒绝执行"
        );
        let canonical = path.canonicalize()?;
        ensure!(
            canonical == path,
            "Node宿主路径包含软链接，请operator提供实际绝对路径"
        );
        let root = path
            .ancestors()
            .find(|p| p.extension().is_some_and(|e| e == "app"))
            .map(Path::to_path_buf)
            .unwrap_or(
                path.parent()
                    .and_then(Path::parent)
                    .context("Node运行库根无效")?
                    .to_path_buf(),
            );
        ensure!(
            root != Path::new("/") && root != Path::new("/usr") && root != Path::new("/Users"),
            "Node运行库根范围过宽"
        );
        Ok(Self {
            path,
            root,
            sha256: digest,
        })
    }
    pub fn recheck(&self) -> Result<()> {
        Self::verify(self.path.clone(), self.sha256.clone()).map(|_| ())
    }
}
fn quoted(path: &Path) -> Result<String> {
    let value = path.to_str().context("沙箱路径须为UTF8")?;
    ensure!(!value.contains(['\0', '\n', '\r']), "沙箱路径含控制字符");
    Ok(serde_json::to_string(value)?)
}
pub fn profile(program: &Program, scratch: &Path) -> Result<String> {
    let executable = quoted(&program.path)?;
    let runtime = quoted(&program.root)?;
    let scratch = quoted(scratch)?;
    Ok(format!(
        r#"(version 1)
(deny default)
(allow process-exec (literal {executable}))
(allow file-read* (subpath {runtime}) (subpath "/System/Library") (subpath "/usr/lib") (subpath "/usr/share") (subpath "/private/var/db/timezone") (literal "/private/etc/localtime") (literal "/dev/urandom") (literal "/dev/null") (literal "/"))
(allow file-read-metadata (path-ancestors {runtime}) (path-ancestors {scratch}) (literal "/System/Volumes/Data/Users"))
(allow file-read* file-write* (subpath {scratch}))
(allow file-map-executable (subpath {runtime}) (subpath "/System/Library") (subpath "/usr/lib"))
(allow file-read-data file-test-existence file-write-data (subpath "/dev/fd") (literal "/dev/null") (literal "/dev/zero"))
(allow sysctl-read)
(allow sysctl-write (sysctl-name "kern.grade_cputype"))
(allow mach-lookup (global-name "com.apple.system.logger"))
(allow signal (target self))
(allow process-info* (target self))
(allow system-mac-syscall (mac-policy-name "vnguard"))
(allow system-mac-syscall (require-all (mac-policy-name "Sandbox") (mac-syscall-number 67)))
"#
    ))
}
