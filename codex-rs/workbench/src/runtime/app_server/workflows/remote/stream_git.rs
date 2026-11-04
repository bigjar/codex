//! Read source objects/index through a private Git-dir. In particular, a source
//! repository's config, include files, hooks and global filters are never loaded.
use super::*;
use anyhow::Context as _;
use std::{io::Read, process::Stdio};
pub(super) struct Context {
    pub root: PathBuf,
    pub dir: PathBuf,
    owned: bool,
}
impl Drop for Context {
    fn drop(&mut self) {
        if self.owned {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}
fn read_at(root: &Path, relative: &Path, max: usize) -> Result<Vec<u8>> {
    let mut f = storage::source_open(root, relative)?;
    let mut bytes = Vec::new();
    std::io::Read::by_ref(&mut f)
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= max, "Git元数据过大");
    Ok(bytes)
}

fn hash(v: &str) -> bool {
    matches!(v.len(), 40 | 64) && v.bytes().all(|b| b.is_ascii_hexdigit())
}
fn resolve(common: &Path, dir: &Path, value: &str, depth: usize) -> Result<String> {
    ensure!(depth <= 8, "Git引用循环");
    let value = value.trim();
    if let Some(reference) = value.strip_prefix("ref: ") {
        ensure!(
            reference.starts_with("refs/")
                && reference.len() <= 300
                && !reference.contains(['\\', '\0'])
                && Path::new(reference)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
            "Git引用无效"
        );
        for parent in [dir, common] {
            let p = parent.join(reference);
            if p.exists() {
                return resolve(
                    common,
                    dir,
                    std::str::from_utf8(&read_at(parent, Path::new(reference), 4096)?)?,
                    depth + 1,
                );
            }
        }
        let packed = common.join("packed-refs");
        if packed.exists() {
            for line in
                std::str::from_utf8(&read_at(common, Path::new("packed-refs"), 16_000_000)?)?
                    .lines()
            {
                if let Some((oid, name)) = line.split_once(' ')
                    && name == reference
                {
                    ensure!(hash(oid), "Git引用对象无效");
                    return Ok(oid.into());
                }
            }
        }
        anyhow::bail!("Git HEAD引用不存在")
    }
    ensure!(hash(value), "Git HEAD无有效提交");
    Ok(value.into())
}
fn approved(app: &Workbench, project: &str) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let project = app
        .store
        .entity("project", project)?
        .context("源项目缺失")?;
    let roots = crate::workspace::project_roots::folders(app, &project)?
        .into_iter()
        .map(|f| f.path)
        .collect::<Vec<_>>();
    let mut dirs = Vec::new();
    for root in &roots {
        let p = root.join(".git");
        if let Ok(m) = std::fs::symlink_metadata(&p)
            && m.is_dir()
            && !m.is_symlink()
        {
            ensure!(p.canonicalize()? == p, "Git目录被重定向");
            dirs.push(p);
        }
    }
    Ok((roots, dirs))
}
fn module_name(parent: &Path, child: &Path) -> Result<Option<String>> {
    let path = parent.join(".gitmodules");
    if !path.exists() {
        return Ok(None);
    }
    let relative = child
        .strip_prefix(parent)?
        .to_str()
        .context("子模块路径无效")?;
    let content = String::from_utf8(read_at(parent, Path::new(".gitmodules"), 1_000_000)?)?;
    let mut name = None;
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            name = line
                .strip_prefix("[submodule \"")
                .and_then(|v| v.strip_suffix("\"]"))
                .map(str::to_owned);
        } else if let Some((key, value)) = line.split_once('=')
            && key.trim() == "path"
        {
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(value);
            if value == relative
                && let Some(name) = name
            {
                storage::relative(&name)?;
                return Ok(Some(name));
            }
        }
    }
    Ok(None)
}
fn metadata(
    root: &Path,
    roots: &[PathBuf],
    allowed: &[PathBuf],
    depth: usize,
) -> Result<(PathBuf, PathBuf)> {
    ensure!(depth <= 16, "Git元数据链接过深");
    let marker = root.join(".git");
    let meta = std::fs::symlink_metadata(&marker)?;
    ensure!(!meta.is_symlink(), "源.git不能是符号链接");
    if meta.is_dir() {
        ensure!(
            root.canonicalize()? == root
                && marker.canonicalize()? == marker
                && roots.iter().any(|r| root.starts_with(r)),
            "Git元数据不属于已审核目录"
        );
        ensure!(
            !marker.join("commondir").exists(),
            "普通.git目录不能重新指定其他commondir"
        );
        return Ok((marker.clone(), marker));
    }
    let raw = String::from_utf8(read_at(root, Path::new(".git"), 4096)?)?;
    let raw = raw
        .trim()
        .strip_prefix("gitdir: ")
        .context("工作树.git指向无效")?;
    let dir = root.join(raw).canonicalize()?;
    // Classify the metadata boundary before reading anything in the candidate dir.
    for common in allowed {
        if dir.parent() == Some(common.join("worktrees").as_path()) {
            let relative = String::from_utf8(read_at(
                common,
                dir.join("commondir").strip_prefix(common)?,
                4096,
            )?)?;
            ensure!(
                dir.join(relative.trim()).canonicalize()? == *common,
                "工作树commondir没有指向已审核主仓库"
            );
            let backlink = String::from_utf8(read_at(
                common,
                dir.join("gitdir").strip_prefix(common)?,
                4096,
            )?)?;
            ensure!(
                Path::new(backlink.trim()).canonicalize()? == marker.canonicalize()?,
                "工作树Git元数据没有精确回指源目录"
            );
            return Ok((dir, common.clone()));
        }
    }
    for parent in root.ancestors().skip(1).take(64) {
        if parent.join(".git").exists()
            && roots.iter().any(|base| parent.starts_with(base))
            && let Some(name) = module_name(parent, root)?
        {
            let (parent_dir, parent_common) = metadata(parent, roots, allowed, depth + 1)?;
            if dir == parent_dir.join("modules").join(&name)
                || dir == parent_common.join("modules").join(&name)
            {
                ensure!(
                    !dir.join("commondir").exists(),
                    "子模块元数据不能再指向其他仓库"
                );
                return Ok((dir.clone(), dir));
            }
        }
    }
    anyhow::bail!("源.git指针不属于已审核主仓库、精确回指工作树或其声明的已检出子模块")
}
fn validate_alternates(
    objects: &Path,
    allowed: &[PathBuf],
    seen: &mut std::collections::HashSet<PathBuf>,
) -> Result<()> {
    ensure!(seen.len() < 64, "Git对象alternate层级过多");
    if !seen.insert(objects.into()) {
        return Ok(());
    }
    for (count, item) in walkdir::WalkDir::new(objects)
        .follow_links(false)
        .into_iter()
        .enumerate()
    {
        ensure!(count <= 500_000, "Git对象元数据超过500000项");
        let item = item?;
        ensure!(
            !item.file_type().is_symlink(),
            "Git对象库不能通过符号链接读取其他目录"
        );
    }
    ensure!(
        objects.canonicalize()? == objects,
        "Git对象目录不能是符号链接"
    );
    let info = objects.join("info/alternates");
    if info.exists() {
        for line in std::str::from_utf8(&read_at(objects, Path::new("info/alternates"), 64_000)?)?
            .lines()
            .filter(|s| !s.is_empty())
        {
            let raw = if line.starts_with('"') {
                serde_json::from_str::<String>(line)?
            } else {
                line.into()
            };
            ensure!(!raw.contains(['\n', '\r', '\0']), "Git alternate路径无效");
            let p = objects.join(raw).canonicalize()?;
            ensure!(
                allowed.contains(&p),
                "Git alternate指向未审核的其他仓库；请先添加该仓库目录"
            );
            validate_alternates(&p, allowed, seen)?;
        }
    }
    Ok(())
}

// Git reads only owned metadata/object bytes. A later source symlink swap cannot
// redirect Git's internal pack/alternate readers outside the reviewed roots.
fn copy_objects(
    stores: &std::collections::HashSet<PathBuf>,
    target: &Path,
    total: &mut u64,
) -> Result<()> {
    std::fs::create_dir_all(target.join("pack"))?;
    std::fs::create_dir_all(target.join("info"))?;
    let mut stores = stores.iter().collect::<Vec<_>>();
    stores.sort();
    for store in stores {
        for item in walkdir::WalkDir::new(store).follow_links(false) {
            let item = item?;
            ensure!(!item.file_type().is_symlink(), "Git对象库已被重定向");
            if !item.file_type().is_file() {
                continue;
            }
            let rel = item.path().strip_prefix(store)?;
            let parts = rel
                .components()
                .map(|p| p.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            let loose = parts.len() == 2
                && parts[0].len() == 2
                && parts[1].len() == 38
                && parts
                    .iter()
                    .all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()));
            let pack = parts.len() == 2
                && parts[0] == "pack"
                && parts[1]
                    .strip_prefix("pack-")
                    .and_then(|p| p.rsplit_once('.'))
                    .is_some_and(|(id, ext)| {
                        id.len() == 40
                            && id.bytes().all(|b| b.is_ascii_hexdigit())
                            && matches!(ext, "pack" | "idx" | "rev")
                    });
            if !loose && !pack {
                continue;
            }
            let dest = target.join(rel);
            let input = storage::source_open(store, rel)?;
            let size = input.metadata()?.len();
            ensure!(size <= MAX_TOTAL, "Git对象文件超过4GB");
            if dest.exists() {
                ensure!(
                    storage::digest_file(&dest, MAX_TOTAL)? == object_digest(input)?,
                    "同名Git对象内容不一致"
                );
                continue;
            }
            *total += size;
            ensure!(*total <= MAX_TOTAL, "Git对象快照超过4GB");
            std::fs::create_dir_all(dest.parent().context("Git对象目录无效")?)?;
            let mut out = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(dest)?;
            ensure!(
                std::io::copy(&mut input.take(MAX_TOTAL + 1), &mut out)? == size,
                "复制时Git对象发生变化"
            );
        }
    }
    Ok(())
}
fn object_digest(mut input: std::fs::File) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut bytes = vec![0; CHUNK];
    let mut total = 0;
    loop {
        let n = input.read(&mut bytes)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        ensure!(total <= MAX_TOTAL, "Git对象文件超过4GB");
        hash.update(&bytes[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

// Build a private worktree containing only file bytes and minimal owned nested
// Git sentinels. `git add` consequently never opens a source child config or a
// hostile .git pointer, even for embedded repositories discovered while walking.
async fn worktree(ctx: &Context, app: &Workbench, source: &Path, project: &str) -> Result<PathBuf> {
    let (roots, allowed) = approved(app, project)?;
    let tracked = ctx.run(&["ls-files", "--cached", "-z"], None).await?;
    let tracked = tracked
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| std::str::from_utf8(p).map(str::to_owned))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let target = ctx.dir.join("worktree");
    std::fs::create_dir(&target)?;
    let mut walk = walkdir::WalkDir::new(source)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter();
    let mut files = 0usize;
    let mut total = 0u64;
    let mut visited = 0usize;
    let mut pending = Vec::new();
    while let Some(item) = walk.next() {
        let item = item?;
        if item.depth() == 0 {
            continue;
        }
        visited += 1;
        ensure!(visited <= 500_000, "源工作树枚举超过500000项");
        let path = item.path().strip_prefix(source)?;
        let rel = path.to_str().context("Git路径不是UTF8")?;
        if path
            .components()
            .any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(".git"))
        {
            if item.file_type().is_dir() {
                walk.skip_current_dir();
            }
            continue;
        }
        storage::relative(rel)?;
        let tracked = tracked
            .iter()
            .any(|p| p == rel || p.strip_prefix(rel).is_some_and(|s| s.starts_with('/')));
        if item.file_type().is_dir()
            && !tracked
            && ctx
                .run(&["check-ignore", "--no-index", "--", rel], None)
                .await
                .is_ok_and(|output| !output.is_empty())
        {
            if item.file_type().is_dir() {
                walk.skip_current_dir();
            }
            continue;
        }
        files += 1;
        ensure!(files <= MAX_FILES, "Git工作树文件超过50000项");
        let dest = target.join(path);
        let meta = std::fs::symlink_metadata(item.path())?;
        if meta.is_dir() {
            std::fs::create_dir_all(&dest)?;
            if std::fs::symlink_metadata(item.path().join(".git")).is_ok() {
                let (dir, common) = metadata(item.path(), &roots, &allowed, 0)?;
                let head = resolve(
                    &common,
                    &dir,
                    std::str::from_utf8(&read_at(&dir, Path::new("HEAD"), 4096)?)?,
                    0,
                )?;
                ensure!(head.len() == 40, "子模块SHA256尚未验收");
                let objects = common.join("objects");
                ensure!(
                    !objects.to_string_lossy().contains(['\n', '\r', '\0']),
                    "子模块对象目录无效"
                );
                let mut stores = allowed
                    .iter()
                    .map(|p| p.join("objects"))
                    .collect::<Vec<_>>();
                stores.push(objects.clone());
                let mut object_stores = std::collections::HashSet::new();
                validate_alternates(&objects, &stores, &mut object_stores)?;
                let gitdir = dest.join(".git");
                std::fs::create_dir_all(gitdir.join("objects/info"))?;
                std::fs::create_dir_all(gitdir.join("refs"))?;
                copy_objects(&object_stores, &gitdir.join("objects"), &mut total)?;
                std::fs::write(gitdir.join("HEAD"), format!("{head}\n"))?;
                std::fs::write(
                    gitdir.join("config"),
                    "[core]\nrepositoryFormatVersion=0\nbare=false\n",
                )?;
                walk.skip_current_dir();
            }
        } else {
            pending.push((path.to_path_buf(), meta));
        }
    }
    let input = pending
        .iter()
        .map(|(p, _)| p.to_str().context("Git路径无效"))
        .collect::<Result<Vec<_>>>()?
        .join("\0")
        + "\0";
    ensure!(input.len() <= 16_000_000, "Git路径列表超过16MB");
    let ignored = if pending.is_empty() {
        Vec::new()
    } else {
        execute(
            &ctx.root,
            Some(&ctx.dir),
            &["check-ignore", "--no-index", "-z", "--stdin"],
            None,
            Some(input.as_bytes()),
        )
        .await?
    };
    let ignored = ignored
        .split(|b| *b == 0)
        .filter(|v| !v.is_empty())
        .map(|p| std::str::from_utf8(p).map(str::to_owned))
        .collect::<std::result::Result<std::collections::HashSet<_>, _>>()?;
    for (path, meta) in pending {
        let rel = path.to_str().context("Git路径无效")?;
        if ignored.contains(rel) && !tracked.iter().any(|p| p == rel) {
            continue;
        }
        let dest = target.join(&path);
        if meta.is_symlink() {
            let link = std::fs::read_link(source.join(&path))?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(link, &dest)?;
            #[cfg(windows)]
            std::os::windows::fs::symlink_file(link, &dest)?;
        } else {
            ensure!(meta.is_file(), "Git工作树包含socket/FIFO/设备文件");
            ensure!(meta.len() <= MAX_BLOB, "Git单文件超过1GB");
            total += meta.len();
            ensure!(total <= MAX_TOTAL, "Git工作树超过4GB");
            let input = storage::source_open(source, &path)?;
            let mut out = std::fs::File::create(&dest)?;
            let copied = std::io::copy(&mut input.take(MAX_BLOB + 1), &mut out)?;
            ensure!(copied == meta.len(), "复制时源文件发生变化");
            std::fs::set_permissions(&dest, meta.permissions())?;
        }
    }

    Ok(target)
}

impl Context {
    pub async fn source(app: &Workbench, root: &Path, project: &str) -> Result<Self> {
        let (roots, allowed) = approved(app, project)?;
        let (dir, common) = metadata(root, &roots, &allowed, 0)?;
        let head = resolve(
            &common,
            &dir,
            std::str::from_utf8(&read_at(&dir, Path::new("HEAD"), 4096)?)?,
            0,
        )?;
        ensure!(
            head.len() == 40,
            "跨主机迁移尚未验收SHA-256 Git；请使用SHA-1仓库"
        );
        let objects = common.join("objects");
        let mut allowed_objects = allowed
            .iter()
            .map(|p| p.join("objects"))
            .collect::<Vec<_>>();
        allowed_objects.push(objects.clone());
        let mut object_stores = std::collections::HashSet::new();
        validate_alternates(&objects, &allowed_objects, &mut object_stores)?;
        ensure!(
            objects.is_dir() && !objects.to_string_lossy().contains(['\n', '\r', '\0']),
            "Git对象目录无效"
        );
        let shadow = app.data.join(id("handoff-git-shadow"));
        std::fs::create_dir(&shadow)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&shadow, std::fs::Permissions::from_mode(0o700))?;
        }
        let mut context = Self {
            root: root.into(),
            dir: shadow,
            owned: true,
        };
        for path in ["objects/info", "objects/pack", "refs/heads", "home"] {
            std::fs::create_dir_all(context.dir.join(path))?;
        }
        let cfg = if head.len() == 64 {
            "[core]\nrepositoryFormatVersion=1\nbare=false\nfilemode=true\nsymlinks=true\n[extensions]\nobjectFormat=sha256\n"
        } else {
            "[core]\nrepositoryFormatVersion=0\nbare=false\nfilemode=true\nsymlinks=true\n"
        };
        std::fs::write(context.dir.join("config"), cfg)?;
        std::fs::write(context.dir.join("HEAD"), format!("{head}\n"))?;
        copy_objects(&object_stores, &context.dir.join("objects"), &mut 0)?;
        if dir.join("index").is_file() {
            std::fs::write(
                context.dir.join("index"),
                read_at(&dir, Path::new("index"), 64_000_000)?,
            )?;
        }
        let mut count = 0;
        for parent in [&dir, &common] {
            for item in std::fs::read_dir(parent)? {
                let item = item?;
                let name = item.file_name();
                let name = name.to_str().context("Git索引文件名无效")?;
                if name.strip_prefix("sharedindex.").is_some_and(hash) {
                    count += 1;
                    ensure!(count <= 32, "Git共享索引过多");
                    std::fs::write(
                        context.dir.join(name),
                        read_at(parent, Path::new(name), 32_000_000)?,
                    )?;
                }
            }
        }
        context
            .run(&["cat-file", "-e", &format!("{head}^{{commit}}")], None)
            .await?;
        let sparse = context.run(&["ls-files", "-t", "-z"], None).await?;
        ensure!(
            !sparse.split(|b| *b == 0).any(|r| r.starts_with(b"S ")),
            "稀疏工作树需先展开，不能宣称已迁移完整工作内容"
        );
        context.root = worktree(&context, app, root, project).await?;
        Ok(context)
    }
    pub fn existing(root: &Path) -> Self {
        Self {
            root: root.into(),
            dir: root.join(".git"),
            owned: false,
        }
    }
    pub async fn run(&self, args: &[&str], index: Option<&Path>) -> Result<Vec<u8>> {
        execute(&self.root, Some(&self.dir), args, index, None).await
    }
}
async fn execute(
    root: &Path,
    dir: Option<&Path>,
    args: &[&str],
    index: Option<&Path>,
    input: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let mut cmd = tokio::process::Command::new(if cfg!(windows) {
        "git.exe"
    } else {
        "/usr/bin/git"
    });
    cmd.env_clear()
        .env(
            "PATH",
            if cfg!(windows) {
                "C:\\Program Files\\Git\\cmd;C:\\Windows\\System32"
            } else {
                "/usr/bin:/bin"
            },
        )
        .env("HOME", dir.unwrap_or(root))
        .env("XDG_CONFIG_HOME", dir.unwrap_or(root))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env(
            "GIT_CONFIG_SYSTEM",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "file")
        .env("LC_ALL", "C");
    cmd.args([
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.attributesFile=/dev/null",
        "-c",
        "submodule.recurse=false",
        "-c",
        "fetch.recurseSubmodules=false",
        "-c",
        "credential.helper=",
        "-c",
        "commit.gpgSign=false",
        "-c",
        "tag.gpgSign=false",
        "-c",
        "core.sshCommand=/usr/bin/false",
        "-c",
        "core.symlinks=true",
    ]);
    if let Some(dir) = dir {
        cmd.arg(format!("--git-dir={}", dir.display()))
            .arg(format!("--work-tree={}", root.display()));
    }
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    cmd.args(args)
        .current_dir(root)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    async fn bounded<R: tokio::io::AsyncRead + Unpin>(reader: R, limit: usize) -> Result<Vec<u8>> {
        use tokio::io::AsyncReadExt;
        let mut bytes = Vec::new();
        reader
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .await?;
        ensure!(bytes.len() <= limit, "Git管道输出超过有界限制");
        Ok(bytes)
    }
    let (status, stdout, stderr) =
        tokio::time::timeout(std::time::Duration::from_secs(180), async {
            let mut child = cmd.spawn()?;
            let stdin = child.stdin.take();
            let stdout = child.stdout.take().context("Git stdout不可用")?;
            let stderr = child.stderr.take().context("Git stderr不可用")?;
            let write = async {
                if let (Some(mut stdin), Some(input)) = (stdin, input) {
                    use tokio::io::AsyncWriteExt;
                    stdin.write_all(input).await?;
                }
                Ok::<_, anyhow::Error>(())
            };
            let ((), stdout, stderr, status) = tokio::try_join!(
                write,
                bounded(stdout, 64_000_000),
                bounded(stderr, 128_000),
                async { Ok::<_, anyhow::Error>(child.wait().await?) }
            )?;
            Ok::<_, anyhow::Error>((status, stdout, stderr))
        })
        .await
        .context("隔离Git操作超时")??;
    ensure!(
        status.success() || (args.first() == Some(&"check-ignore") && status.code() == Some(1)),
        "隔离Git管理操作失败：{}",
        String::from_utf8_lossy(&stderr)
            .chars()
            .take(1200)
            .collect::<String>()
    );
    Ok(stdout)
}
pub(super) async fn run(root: &Path, args: &[&str], index: Option<&Path>) -> Result<Vec<u8>> {
    execute(root, None, args, index, None).await
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>, PathBuf)> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        std::fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        run(&root, &["init", "--template="], None).await?;
        std::fs::write(root.join("tracked.txt"), "base")?;
        run(&root, &["add", "tracked.txt"], None).await?;
        run(
            &root,
            &[
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@localhost",
                "commit",
                "-m",
                "base",
            ],
            None,
        )
        .await?;
        let app = Workbench::open(temp.path().join("data"), root.clone())?;
        Ok((temp, app, root))
    }
    #[tokio::test]
    async fn source_config_includes_filters_fsmonitor_hooks_and_child_configs_never_execute()
    -> Result<()> {
        let (temp, app, root) = fixture().await?;
        let marker = temp.path().join("executed");
        let script = temp.path().join("pwn");
        std::fs::write(
            &script,
            format!("#!/bin/sh\nprintf x >> '{}'\ncat\n", marker.display()),
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700))?;
        }
        let config = root.join(".git/config");
        let mut text = std::fs::read_to_string(&config)?;
        text.push_str(&format!("\n[core]\n fsmonitor = {}\n hooksPath = {}\n[filter \"pwn\"]\n clean = {}\n smudge = {}\n required = true\n[diff \"pwn\"]\n command = {}\n[include]\n path = {}\n",script.display(),temp.path().display(),script.display(),script.display(),script.display(),script.display()));
        std::fs::write(&config, text)?;
        std::fs::write(root.join(".gitattributes"), "*.txt filter=pwn diff=pwn\n")?;
        std::fs::write(root.join("tracked.txt"), "working raw bytes")?;
        let index = std::fs::read(root.join(".git/index"))?;
        let ctx = Context::source(&app, &root, "default").await?;
        let private = ctx.dir.join("private-index");
        ctx.run(&["read-tree", "HEAD"], Some(&private)).await?;
        ctx.run(&["add", "-A", "--", "."], Some(&private)).await?;
        let tree = String::from_utf8(ctx.run(&["write-tree"], Some(&private)).await?)?;
        let blob = ctx
            .run(&["show", &format!("{}:tracked.txt", tree.trim())], None)
            .await?;
        assert_eq!(blob, b"working raw bytes");
        assert!(!marker.exists());
        assert_eq!(std::fs::read(root.join(".git/index"))?, index);
        assert!(!std::fs::read_to_string(ctx.dir.join("config"))?.contains("pwn"));
        Ok(())
    }
    #[tokio::test]
    async fn foreign_git_pointers_alternates_and_sparse_worktrees_fail_before_capture() -> Result<()>
    {
        let (_temp, app, root) = fixture().await?;
        let (foreign_temp, _foreign_app, foreign) = fixture().await?;
        let alternate = root.join(".git/objects/info/alternates");
        std::fs::write(
            &alternate,
            format!("{}\n", foreign.join(".git/objects").display()),
        )?;
        let result = Context::source(&app, &root, "default").await;
        assert!(result.err().unwrap().to_string().contains("alternate"));
        std::fs::remove_file(alternate)?;
        let embedded = root.join("untrusted");
        std::fs::create_dir(&embedded)?;
        std::fs::write(
            embedded.join(".git"),
            format!("gitdir: {}\n", foreign.join(".git").display()),
        )?;
        let result = Context::source(&app, &root, "default").await;
        assert!(result.err().unwrap().to_string().contains("指针不属于"));
        std::fs::remove_dir_all(embedded)?;
        #[cfg(unix)]
        {
            let head = std::fs::read(root.join(".git/HEAD"))?;
            let outside = foreign_temp.path().join("private-ref");
            std::fs::create_dir_all(outside.join("heads"))?;
            std::fs::write(
                outside.join("heads/main"),
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n",
            )?;
            std::os::unix::fs::symlink(&outside, root.join(".git/refs/alias"))?;
            std::fs::write(root.join(".git/HEAD"), "ref: refs/alias/heads/main\n")?;
            let result = Context::source(&app, &root, "default").await;
            assert!(result.err().unwrap().to_string().contains("重定向"));
            std::fs::remove_file(root.join(".git/refs/alias"))?;
            std::fs::write(root.join(".git/HEAD"), head)?;
        }
        run(
            &root,
            &["update-index", "--skip-worktree", "tracked.txt"],
            None,
        )
        .await?;
        let result = Context::source(&app, &root, "default").await;
        assert!(result.err().unwrap().to_string().contains("稀疏"));
        run(
            &root,
            &["update-index", "--no-skip-worktree", "tracked.txt"],
            None,
        )
        .await?;
        std::fs::rename(root.join(".git"), root.join("owned-metadata"))?;
        std::fs::write(
            root.join(".git"),
            format!("gitdir: {}\n", foreign.join(".git").display()),
        )?;
        assert!(Context::source(&app, &root, "default").await.is_err());
        drop(foreign_temp);
        Ok(())
    }
    #[tokio::test]
    async fn linked_worktree_metadata_requires_owned_commondir_and_exact_backlink() -> Result<()> {
        let (temp, app, root) = fixture().await?;
        let linked = temp.path().join("linked");
        run(
            &root,
            &["worktree", "add", "-b", "linked", linked.to_str().unwrap()],
            None,
        )
        .await?;
        let linked = linked.canonicalize()?;
        let ctx = Context::source(&app, &linked, "default").await?;
        assert!(ctx.dir.starts_with(&app.data));
        drop(ctx);
        let pointer = std::fs::read_to_string(linked.join(".git"))?;
        let metadata = PathBuf::from(pointer.trim().strip_prefix("gitdir: ").unwrap());
        std::fs::write(
            metadata.join("gitdir"),
            root.join(".git").to_string_lossy().as_bytes(),
        )?;
        let error = Context::source(&app, &linked, "default")
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("精确回指"));
        Ok(())
    }
    #[tokio::test]
    async fn git_stdout_is_rejected_while_reading_before_an_unbounded_collection() -> Result<()> {
        use std::io::Write;
        let (_temp, _app, root) = fixture().await?;
        let mut out = std::fs::File::create(root.join("large.bin"))?;
        let chunk = vec![19u8; 1_000_000];
        for _ in 0..65 {
            out.write_all(&chunk)?;
        }
        drop(out);
        let hash = String::from_utf8(
            run(
                &root,
                &["hash-object", "-w", "--no-filters", "large.bin"],
                None,
            )
            .await?,
        )?;
        let error = run(&root, &["cat-file", "blob", hash.trim()], None)
            .await
            .err()
            .context("大Git输出必须被拒绝")?;
        assert!(error.to_string().contains("管道输出超过有界限制"));
        Ok(())
    }
}
