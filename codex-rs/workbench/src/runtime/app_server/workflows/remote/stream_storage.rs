//! Disk-backed, immutable, hash-addressed transfer material. HTTP carries one
//! bounded chunk, never an entire repository or rollout encoded as one Value.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::Component,
};

pub(super) const CHUNK: usize = 1_000_000;
pub(super) const MAX_TOTAL: u64 = 4_000_000_000;
pub(super) const MAX_BLOB: u64 = 1_000_000_000;
pub(super) const MAX_FILES: usize = 50_000;
pub(super) const MAX_MANIFEST: usize = 12_000_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Blob {
    pub hash: String,
    pub size: u64,
    pub chunks: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub path: String,
    pub kind: String,
    pub blob: Option<String>,
    pub executable: bool,
    pub target: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Root {
    pub id: String,
    pub source: String,
    pub kind: String,
    pub state: Value,
    pub bundle: Option<String>,
    pub entries: Vec<Entry>,
    pub submodules: Vec<Root>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub protocol: u32,
    pub wire_stamp: String,
    pub source_host: String,
    pub source_thread: String,
    pub source_project: String,
    pub source_native_id: String,
    pub title: String,
    pub rollout: String,
    pub transcript: String,
    pub roots: Vec<Root>,
    pub blobs: Vec<Blob>,
    pub message_count: usize,
}
pub(super) fn hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}
pub(super) fn relative(raw: &str) -> Result<PathBuf> {
    ensure!(
        !raw.is_empty()
            && raw.len() <= 4096
            && !raw.contains('\\')
            && !raw.chars().any(char::is_control)
            && !Path::new(raw).is_absolute(),
        "迁移相对路径无效"
    );
    let path = Path::new(raw);
    ensure!(
        path.components().all(|c| matches!(c, Component::Normal(_))),
        "迁移路径不能包含特殊组件"
    );
    ensure!(
        !path
            .components()
            .any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(".git")),
        "不能迁移Git私有元数据路径"
    );
    Ok(path.into())
}
pub(super) fn spool(app: &Workbench, side: &str, op: &str) -> Result<PathBuf> {
    ensure!(
        matches!(side, "source" | "target") && valid_id(op),
        "迁移操作身份无效"
    );
    let mut path = app.data.clone();
    for part in ["remote-handoff-stream", side, op] {
        path.push(part);
        if path.exists() {
            let m = std::fs::symlink_metadata(&path)?;
            ensure!(m.is_dir() && !m.is_symlink(), "迁移暂存目录被重定向");
        } else {
            std::fs::create_dir(&path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
            }
        }
    }
    Ok(path)
}
pub(super) fn file(root: &Path, name: &str) -> Result<PathBuf> {
    ensure!(hash(name), "内容摘要无效");
    let p = root.join(name);
    if let Ok(meta) = std::fs::symlink_metadata(&p) {
        ensure!(meta.is_file() && !meta.is_symlink(), "迁移文件被重定向");
    }
    Ok(p)
}
pub(super) fn digest_file(path: &Path, limit: u64) -> Result<String> {
    let mut f = source_open(
        path.parent().context("源路径缺父目录")?,
        Path::new(path.file_name().context("源路径无效")?),
    )?;
    let mut h = Sha256::new();
    let mut b = vec![0; CHUNK];
    let mut n = 0;
    loop {
        let used = f.read(&mut b)?;
        if used == 0 {
            break;
        }
        n += used as u64;
        ensure!(n <= limit, "迁移文件超过大小限制");
        h.update(&b[..used]);
    }
    Ok(format!("{:x}", h.finalize()))
}
pub(super) fn source_open(root: &Path, relative: &Path) -> Result<File> {
    #[cfg(unix)]
    {
        use std::{
            ffi::CString,
            os::{
                fd::{AsRawFd, FromRawFd},
                unix::ffi::OsStrExt,
            },
        };
        fn open(parent: i32, name: &std::ffi::OsStr, flags: i32) -> Result<File> {
            let name = CString::new(name.as_bytes())?;
            let fd = unsafe {
                libc::openat(
                    parent,
                    name.as_ptr(),
                    flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            ensure!(
                fd >= 0,
                "源目录或文件已变化/重定向: {}",
                std::io::Error::last_os_error()
            );
            Ok(unsafe { File::from_raw_fd(fd) })
        }
        ensure!(root.is_absolute(), "源根路径必须绝对化");
        let fd = unsafe {
            libc::open(
                c"/".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        ensure!(fd >= 0, "源文件系统根不可用");
        let mut dir = unsafe { File::from_raw_fd(fd) };
        for component in root.components() {
            match component {
                Component::RootDir => {}
                Component::Normal(name) => {
                    dir = open(dir.as_raw_fd(), name, libc::O_RDONLY | libc::O_DIRECTORY)?;
                }
                _ => anyhow::bail!("源根路径包含特殊组件"),
            }
        }
        let parts = relative.components().collect::<Vec<_>>();
        ensure!(
            !parts.is_empty() && parts.iter().all(|c| matches!(c, Component::Normal(_))),
            "源路径不是普通相对路径"
        );
        for part in &parts[..parts.len() - 1] {
            dir = open(
                dir.as_raw_fd(),
                part.as_os_str(),
                libc::O_RDONLY | libc::O_DIRECTORY,
            )?;
        }
        let f = open(
            dir.as_raw_fd(),
            parts[parts.len() - 1].as_os_str(),
            libc::O_RDONLY,
        )?;
        ensure!(f.metadata()?.is_file(), "源文件不是普通文件");
        Ok(f)
    }
    #[cfg(not(unix))]
    {
        let p = root.join(relative);
        ensure!(
            p.canonicalize()?.starts_with(root.canonicalize()?)
                && !std::fs::symlink_metadata(&p)?.is_symlink(),
            "源路径被重定向"
        );
        Ok(File::open(p)?)
    }
}
pub(super) fn put_reader(
    root: &Path,
    mut input: impl Read,
    blobs: &mut BTreeMap<String, Blob>,
) -> Result<String> {
    let temporary = root.join(id("part"));
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        output.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    let result = (|| {
        let mut all = Sha256::new();
        let mut chunks = Vec::new();
        let mut size = 0;
        let mut buffer = vec![0; CHUNK];
        loop {
            let mut used = 0;
            while used < CHUNK {
                let n = input.read(&mut buffer[used..])?;
                if n == 0 {
                    break;
                }
                used += n;
            }
            if used == 0 {
                break;
            }
            size += used as u64;
            ensure!(size <= MAX_BLOB, "单个迁移对象超过1GB");
            all.update(&buffer[..used]);
            chunks.push(sha(&buffer[..used]));
            output.write_all(&buffer[..used])?;
        }
        output.sync_all()?;
        let hash = format!("{:x}", all.finalize());
        let target = file(root, &hash)?;
        if target.exists() {
            ensure!(
                digest_file(&target, MAX_BLOB)? == hash,
                "迁移内容寻址文件损坏"
            );
            std::fs::remove_file(&temporary)?;
        } else {
            std::fs::rename(&temporary, target)?;
        }
        let blob = Blob {
            hash: hash.clone(),
            size,
            chunks,
        };
        if let Some(prior) = blobs.get(&hash) {
            ensure!(prior == &blob, "内容摘要碰撞");
        }
        blobs.insert(hash.clone(), blob);
        ensure!(
            blobs.values().map(|b| b.size).sum::<u64>() <= MAX_TOTAL,
            "迁移总量超过4GB"
        );
        Ok(hash)
    })();
    let _ = std::fs::remove_file(temporary);
    result
}
pub(super) fn validate_links(entries: &[Entry]) -> Result<()> {
    let links: BTreeMap<_, _> = entries
        .iter()
        .filter(|e| e.kind == "symlink")
        .map(|e| (e.path.clone(), e.target.as_deref().unwrap_or("")))
        .collect();
    for (from, target) in &links {
        ensure!(
            !target.is_empty()
                && target.len() <= 4096
                && !target.contains(['\\', '\0'])
                && !Path::new(target).is_absolute(),
            "链接目标必须是根内相对路径"
        );
        let mut pending = VecDeque::new();
        for c in Path::new(from)
            .parent()
            .unwrap_or(Path::new(""))
            .components()
            .chain(Path::new(target).components())
        {
            pending.push_back(c.as_os_str().to_string_lossy().into_owned());
        }
        let mut stack = Vec::<String>::new();
        let mut hops = 0;
        while let Some(part) = pending.pop_front() {
            match part.as_str() {
                "." => {}
                ".." => {
                    ensure!(stack.pop().is_some(), "符号链接超出迁移根目录");
                }
                "" => {}
                _ => {
                    ensure!(
                        !part.eq_ignore_ascii_case(".git"),
                        "符号链接不能指向Git私有元数据"
                    );
                    stack.push(part);
                    if let Some(next) = links.get(&stack.join("/")) {
                        hops += 1;
                        ensure!(hops <= 40, "符号链接循环或层级过深");
                        stack.pop();
                        for c in Path::new(next).components().rev() {
                            pending.push_front(c.as_os_str().to_string_lossy().into_owned());
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
pub(super) fn validate(m: &Manifest) -> Result<()> {
    ensure!(
        m.protocol == 2 && m.wire_stamp == stamp() && m.roots.len() <= 12 && !m.roots.is_empty(),
        "迁移协议/目录数量不兼容"
    );
    uuid::Uuid::parse_str(&m.source_host)?;
    ensure!(
        valid_id(&m.source_thread) && valid_id(&m.source_project),
        "源身份无效"
    );
    codex_protocol::ThreadId::from_string(&m.source_native_id)?;
    ensure!(
        m.blobs.len() <= MAX_FILES + 200
            && m.blobs.iter().map(|b| b.size).sum::<u64>() <= MAX_TOTAL,
        "迁移对象过多或总量过大"
    );
    let mut blobs = BTreeMap::new();
    for b in &m.blobs {
        ensure!(
            hash(&b.hash)
                && b.size <= MAX_BLOB
                && b.chunks.len() == (b.size as usize).div_ceil(CHUNK)
                && b.chunks.iter().all(|s| hash(s))
                && blobs.insert(b.hash.clone(), b).is_none(),
            "迁移对象或chunk manifest无效"
        );
    }
    ensure!(
        blobs.contains_key(&m.rollout)
            && blobs
                .get(&m.transcript)
                .is_some_and(|b| b.size <= 64_000_000)
            && m.message_count <= 10000,
        "迁移上下文对象缺失"
    );
    fn root(
        r: &Root,
        blobs: &BTreeMap<String, &Blob>,
        count: &mut usize,
        depth: usize,
    ) -> Result<()> {
        ensure!(
            depth <= 8
                && (if depth == 0 {
                    valid_id(&r.id)
                } else {
                    relative(&r.id).is_ok()
                })
                && matches!(r.kind.as_str(), "git" | "directory"),
            "迁移根类型/子模块深度无效"
        );
        let mut names = HashSet::new();
        for e in &r.entries {
            relative(&e.path)?;
            ensure!(
                names.insert(e.path.to_lowercase()),
                "目标平台路径大小写冲突"
            );
            ensure!(
                matches!(e.kind.as_str(), "file" | "directory" | "symlink"),
                "迁移文件类型无效"
            );
            if e.kind == "file" {
                ensure!(
                    e.blob.as_ref().is_some_and(|h| blobs.contains_key(h)),
                    "文件对象缺失"
                );
            }
            *count += 1;
            ensure!(*count <= MAX_FILES, "迁移文件过多");
        }
        validate_links(&r.entries)?;
        if r.kind == "git" {
            ensure!(
                r.bundle.as_ref().is_some_and(|h| blobs.contains_key(h)),
                "Git bundle缺失"
            );
            for key in [
                "head",
                "index_tree",
                "working_tree",
                "index_commit",
                "working_commit",
            ] {
                let v = r.state[key].as_str().unwrap_or("");
                ensure!(
                    v.len() == 40 && v.bytes().all(|b| b.is_ascii_hexdigit()),
                    "Git对象身份无效"
                );
            }
            for key in ["head_bytes", "index_tree_bytes", "working_tree_bytes"] {
                ensure!(
                    r.state[key].as_u64().is_some_and(|n| n <= MAX_TOTAL),
                    "Git检出大小声明无效"
                );
            }
        } else {
            ensure!(
                r.bundle.is_none() && r.submodules.is_empty(),
                "普通目录不能包含Git bundle或子模块"
            );
        }
        let mut subpaths = Vec::<String>::new();
        for s in &r.submodules {
            ensure!(s.kind == "git", "Gitlink必须携带完整Git子模块快照");
            let folded = s.id.to_lowercase();
            ensure!(
                !subpaths.iter().any(|p| p == &folded
                    || folded.strip_prefix(p).is_some_and(|v| v.starts_with('/'))
                    || p.strip_prefix(&folded).is_some_and(|v| v.starts_with('/'))),
                "子模块目录重复、重叠或存在大小写别名"
            );
            subpaths.push(folded);
            relative(&s.id)?;
            root(s, blobs, count, depth + 1)?;
        }
        Ok(())
    }
    let mut ids = HashSet::new();
    let mut count = 0;
    for r in &m.roots {
        ensure!(
            ids.insert(r.id.to_lowercase()),
            "目录标识重复或存在大小写别名"
        );
        root(r, &blobs, &mut count, 0)?;
    }
    fn expanded(r: &Root, blobs: &BTreeMap<String, &Blob>) -> Result<u64> {
        let mut bytes = if r.kind == "git" {
            r.state["working_tree_bytes"]
                .as_u64()
                .context("Git大小缺失")?
        } else {
            r.entries
                .iter()
                .filter_map(|e| e.blob.as_ref())
                .map(|h| blobs[h].size)
                .sum()
        };
        for sub in &r.submodules {
            bytes += expanded(sub, blobs)?;
            ensure!(bytes <= MAX_TOTAL, "迁移检出内容超过4GB");
        }
        Ok(bytes)
    }
    let mut expanded_bytes = 0;
    for r in &m.roots {
        expanded_bytes += expanded(r, &blobs)?;
        ensure!(expanded_bytes <= MAX_TOTAL, "迁移全部根的检出内容超过4GB");
    }
    ensure!(
        serde_json::to_vec(m)?.len() <= MAX_MANIFEST,
        "迁移manifest过大"
    );
    Ok(())
}

pub(super) fn validate_submodule_paths(root: &Root, actual: &[String]) -> Result<()> {
    let declared = root
        .submodules
        .iter()
        .map(|s| s.id.as_str())
        .collect::<HashSet<_>>();
    let actual = actual.iter().map(String::as_str).collect::<HashSet<_>>();
    ensure!(
        declared == actual,
        "manifest子模块集合与实际Git工作树gitlinks不符"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_link_resolution_rejects_escape_after_another_link() -> Result<()> {
        let e = |path: &str, target: &str| Entry {
            path: path.into(),
            kind: "symlink".into(),
            blob: None,
            executable: false,
            target: Some(target.into()),
        };
        assert!(validate_links(&[e("a", "b/../outside"), e("b", ".")]).is_err());
        assert!(validate_links(&[e("sub/a", "../file")]).is_ok());
        assert!(validate_links(&[e("a", "b"), e("b", "a")]).is_err());
        assert!(relative("a/../b").is_err());
        Ok(())
    }
    #[test]
    fn disk_blobs_are_bounded_chunks_and_content_addressed() -> Result<()> {
        let t = tempfile::tempdir()?;
        let root = t.path().canonicalize()?;
        let mut m = BTreeMap::new();
        let bytes = vec![42; CHUNK * 17 + 333];
        let h = put_reader(&root, &bytes[..], &mut m)?;
        assert_eq!(m[&h].chunks.len(), 18);
        assert_eq!(m[&h].size, bytes.len() as u64);
        assert_eq!(digest_file(&file(&root, &h)?, MAX_BLOB)?, h);
        assert_eq!(put_reader(&root, &bytes[..], &mut m)?, h);
        assert_eq!(m.len(), 1);
        Ok(())
    }
    #[test]
    fn manifest_root_aliases_and_submodule_coverage_are_rejected_before_import() -> Result<()> {
        let hash = sha(b"");
        let directory = Root {
            id: "Primary".into(),
            source: "/approved/primary".into(),
            kind: "directory".into(),
            state: json!({}),
            bundle: None,
            entries: vec![],
            submodules: vec![],
        };
        let mut second = directory.clone();
        second.id = "secondary".into();
        let mut manifest = Manifest {
            protocol: 2,
            wire_stamp: stamp(),
            source_host: uuid::Uuid::new_v4().to_string(),
            source_thread: "thread".into(),
            source_project: "default".into(),
            source_native_id: codex_protocol::ThreadId::new().to_string(),
            title: "fixture".into(),
            rollout: hash.clone(),
            transcript: hash.clone(),
            roots: vec![directory, second],
            blobs: vec![Blob {
                hash: hash.clone(),
                size: 0,
                chunks: vec![],
            }],
            message_count: 0,
        };
        validate(&manifest)?;
        manifest.roots[1].id = "primary".into();
        assert!(validate(&manifest).is_err());
        manifest.roots.truncate(1);
        let oid = "a".repeat(40);
        let mut git = Root {
            id: "git".into(),
            source: "/approved/git".into(),
            kind: "git".into(),
            state: json!({"head":oid,"index_tree":oid,"working_tree":oid,"index_commit":oid,"working_commit":oid,"head_bytes":0,"index_tree_bytes":0,"working_tree_bytes":0}),
            bundle: Some(hash),
            entries: vec![],
            submodules: vec![],
        };
        let mut child = git.clone();
        child.id = "vendor/module".into();
        git.submodules.push(child.clone());
        manifest.roots = vec![git.clone()];
        validate(&manifest)?;
        validate_submodule_paths(&git, &["vendor/module".into()])?;
        assert!(validate_submodule_paths(&git, &[]).is_err());
        assert!(
            validate_submodule_paths(&git, &["vendor/module".into(), "undeclared".into()]).is_err()
        );
        child.id = "vendor/Module".into();
        manifest.roots[0].submodules.push(child);
        assert!(validate(&manifest).is_err());
        manifest.roots[0].submodules.truncate(1);
        manifest.roots[0].submodules[0].kind = "directory".into();
        assert!(validate(&manifest).is_err());
        Ok(())
    }
}
