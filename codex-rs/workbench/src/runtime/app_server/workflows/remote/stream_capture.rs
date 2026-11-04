use super::*;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
};

fn text(bytes: Vec<u8>) -> Result<String> {
    Ok(String::from_utf8(bytes)?.trim().into())
}
fn protected(path: &Path) -> bool {
    path.components().any(|p| {
        let s = p.as_os_str().to_string_lossy().to_ascii_lowercase();
        matches!(
            s.as_str(),
            ".git"
                | ".ssh"
                | ".aws"
                | ".agent-state"
                | ".agent-tmp"
                | "auth.json"
                | ".env"
                | ".agent-project.json"
        ) || s.starts_with(".env.")
    })
}
fn executable(meta: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}
fn directory(
    root: &Path,
    store: Option<&Path>,
    blobs: &mut BTreeMap<String, Blob>,
) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    let mut walk = walkdir::WalkDir::new(root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter();
    while let Some(next) = walk.next() {
        let item = next?;
        if item.depth() == 0 {
            continue;
        }
        let path = item.path().strip_prefix(root)?;
        if protected(path) {
            if item.file_type().is_dir() {
                walk.skip_current_dir()
            }
            continue;
        }
        let rel = path
            .to_str()
            .context("非UTF8路径不能迁移")?
            .replace('\\', "/");
        relative(&rel)?;
        let meta = std::fs::symlink_metadata(item.path())?;
        let mut entry = Entry {
            path: rel,
            kind: String::new(),
            blob: None,
            executable: executable(&meta),
            target: None,
        };
        if meta.is_symlink() {
            entry.kind = "symlink".into();
            entry.target = Some(
                std::fs::read_link(item.path())?
                    .to_str()
                    .context("链接目标不是UTF8")?
                    .into(),
            );
        } else if meta.is_dir() {
            entry.kind = "directory".into();
        } else {
            ensure!(meta.is_file(), "不能迁移socket/FIFO/设备文件");
            entry.kind = "file".into();
            let f = source_open(root, path)?;
            entry.blob = Some(if let Some(store) = store {
                put_reader(store, f, blobs)?
            } else {
                digest_source(f)?
            });
        }
        entries.push(entry);
        ensure!(entries.len() <= MAX_FILES, "迁移目录文件过多");
    }
    validate_links(&entries)?;
    Ok(entries)
}
fn digest_source(mut f: std::fs::File) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut h = Sha256::new();
    let mut bytes = vec![0; CHUNK];
    let mut size = 0;
    loop {
        let n = f.read(&mut bytes)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        ensure!(size <= MAX_BLOB, "源文件过大");
        h.update(&bytes[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}
pub(super) async fn git_state(app: &Workbench, root: &Path, project: &str) -> Result<Value> {
    ensure!(!app.data.starts_with(root), "迁移根包含宿主私有数据");
    let ctx = git_isolation::Context::source(app, root, project).await?;
    state(&ctx).await
}
pub(super) async fn target_state(root: &Path) -> Result<Value> {
    state(&git_isolation::Context::existing(root)).await
}
async fn state(ctx: &git_isolation::Context) -> Result<Value> {
    let head = text(ctx.run(&["rev-parse", "HEAD"], None).await?)?;
    let index = text(ctx.run(&["write-tree"], None).await?)?;
    let private = ctx.dir.join(id("transfer-index"));
    let result = async {
        ctx.run(&["read-tree", &head], Some(&private)).await?;
        ctx.run(&["add", "-A", "--", "."], Some(&private)).await?;
        text(ctx.run(&["write-tree"], Some(&private)).await?)
    }
    .await;
    let _ = std::fs::remove_file(private);
    Ok(json!({"head":head,"index_tree":index,"working_tree":result?}))
}
pub(super) async fn tree_entries(root: &Path, tree: &str) -> Result<(Vec<Entry>, Vec<String>)> {
    entries(&git_isolation::Context::existing(root), tree).await
}
async fn entries(ctx: &git_isolation::Context, tree: &str) -> Result<(Vec<Entry>, Vec<String>)> {
    let listing = ctx.run(&["ls-tree", "-r", "-z", tree], None).await?;
    ensure!(listing.len() <= MAX_MANIFEST, "Git目录清单过大");
    let mut links = Vec::new();
    let mut submodules = Vec::new();
    let mut names = HashSet::new();
    for row in listing.split(|b| *b == 0).filter(|v| !v.is_empty()) {
        let row_text = std::str::from_utf8(row)?;
        let (info, path) = row_text.split_once('\t').context("Git树条目无效")?;
        relative(path)?;
        ensure!(names.insert(path.to_lowercase()), "Git路径存在大小写冲突");
        let fields = info.split_whitespace().collect::<Vec<_>>();
        ensure!(fields.len() == 3, "Git树条目无效");
        if fields[0] == "120000" {
            let target = text(ctx.run(&["cat-file", "blob", fields[2]], None).await?)?;
            links.push(Entry {
                path: path.into(),
                kind: "symlink".into(),
                target: Some(target),
                blob: None,
                executable: false,
            });
        }
        if fields[0] == "160000" {
            submodules.push(path.into());
        }
    }
    validate_links(&links)?;
    Ok((links, submodules))
}
pub(super) async fn tree_size(root: &Path, tree: &str) -> Result<u64> {
    size(&git_isolation::Context::existing(root), tree).await
}
async fn size(ctx: &git_isolation::Context, tree: &str) -> Result<u64> {
    let listing = ctx.run(&["ls-tree", "-r", "-l", "-z", tree], None).await?;
    ensure!(listing.len() <= MAX_MANIFEST, "Git文件清单过大");
    let mut size = 0;
    let mut count = 0;
    for entry in listing.split(|b| *b == 0).filter(|v| !v.is_empty()) {
        count += 1;
        ensure!(count <= MAX_FILES, "Git文件数超过50000");
        let entry = std::str::from_utf8(entry)?;
        let (info, _) = entry.split_once('\t').context("Git文件清单格式无效")?;
        let fields = info.split_whitespace().collect::<Vec<_>>();
        ensure!(fields.len() == 4, "Git文件大小字段无效");
        if fields[1] == "blob" {
            let bytes = fields[3].parse::<u64>()?;
            ensure!(bytes <= MAX_BLOB, "Git单文件超过1GB");
            size += bytes;
            ensure!(size <= MAX_TOTAL, "Git检出内容超过4GB");
        }
    }
    Ok(size)
}
async fn commit(
    ctx: &git_isolation::Context,
    tree: &str,
    parent: &str,
    message: &str,
) -> Result<String> {
    text(
        ctx.run(
            &[
                "-c",
                "user.name=NEXUS Workbench",
                "-c",
                "user.email=workbench@localhost",
                "-c",
                "commit.gpgSign=false",
                "commit-tree",
                tree,
                "-p",
                parent,
                "-m",
                message,
            ],
            None,
        )
        .await?,
    )
}
#[async_recursion::async_recursion]
#[allow(clippy::too_many_arguments)] // frozen project/root/operation and owned blob sink are separate authorities
async fn git_root(
    app: &Workbench,
    root: &Path,
    root_id: &str,
    project: &str,
    op: &str,
    store: &Path,
    blobs: &mut BTreeMap<String, Blob>,
    depth: usize,
) -> Result<Root> {
    ensure!(depth <= 8, "子模块层级超过8");
    let ctx = git_isolation::Context::source(app, root, project).await?;
    let mut state = state(&ctx).await?;
    let mut links = Vec::new();
    let mut subpaths = HashSet::new();
    for key in ["head", "index_tree", "working_tree"] {
        let (next, subs) = entries(&ctx, field(&state, key)?).await?;
        state[format!("{key}_bytes")] = json!(size(&ctx, field(&state, key)?).await?);
        if key == "working_tree" {
            links = next;
            subpaths.extend(subs);
        }
    }
    // Keep one copy per link path for informational display; every tree has
    // already been validated independently before any receiver checkout.
    let mut by_path = BTreeMap::new();
    for e in links {
        by_path.insert(e.path.clone(), e);
    }
    let entries = by_path.into_values().collect();
    let index = commit(
        &ctx,
        field(&state, "index_tree")?,
        field(&state, "head")?,
        "Workbench transfer staging",
    )
    .await?;
    let working = commit(
        &ctx,
        field(&state, "working_tree")?,
        &index,
        "Workbench transfer worktree",
    )
    .await?;
    state["index_commit"] = json!(index);
    state["working_commit"] = json!(working);
    let reference = format!(
        "refs/nexus/transfer/{}",
        sha(format!("{op}:{}", root.display()).as_bytes())
    );
    let output = store.join(id("git-bundle"));
    ctx.run(&["update-ref", &reference, &working, ""], None)
        .await?;
    let result = async {
        ctx.run(
            &[
                "bundle",
                "create",
                output.to_str().context("bundle路径无效")?,
                "HEAD",
                &reference,
            ],
            None,
        )
        .await?;
        let digest = put_reader(store, std::fs::File::open(&output)?, blobs)?;
        Ok::<_, anyhow::Error>(digest)
    }
    .await;
    let _ = ctx
        .run(&["update-ref", "-d", &reference, &working], None)
        .await;
    let _ = std::fs::remove_file(output);
    let bundle = result?;
    let mut submodules = Vec::new();
    let mut paths = subpaths.into_iter().collect::<Vec<_>>();
    paths.sort();
    for path in paths {
        let relative = relative(&path)?;
        let sub = root.join(relative);
        let canonical = sub
            .canonicalize()
            .context("子模块须已在本地检出；不会自动联网")?;
        ensure!(
            canonical == sub && canonical.starts_with(root) && sub.is_dir(),
            "子模块目录缺失或被重定向"
        );
        submodules.push(git_root(app, &sub, &path, project, op, store, blobs, depth + 1).await?);
    }
    Ok(Root {
        id: root_id.into(),
        source: root.to_string_lossy().into(),
        kind: "git".into(),
        state,
        bundle: Some(bundle),
        entries,
        submodules,
    })
}
fn rollout_blob(
    app: &Workbench,
    mapping: &Value,
    store: &Path,
    blobs: &mut BTreeMap<String, Blob>,
) -> Result<String> {
    let path = Path::new(field(mapping, "rollout")?);
    let input = source_open(
        path.parent().context("历史路径无效")?,
        Path::new(path.file_name().context("历史路径无效")?),
    )?;
    ensure!(input.metadata()?.len() <= MAX_BLOB, "原生历史超过1GB");
    let mut reader = BufReader::new(input);
    let temporary = store.join(id("rollout"));
    let mut output = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    let result = (|| {
        let mut line = Vec::new();
        let mut first = true;
        loop {
            line.clear();
            let n = std::io::Read::by_ref(&mut reader)
                .take(32_000_001)
                .read_until(b'\n', &mut line)?;
            if n == 0 {
                break;
            }
            ensure!(n <= 32_000_000, "单条原生历史超过32MB");
            let value: Value = serde_json::from_slice(&line)?;
            if first {
                ensure!(
                    value["type"] == "session_meta" && value["payload"]["id"] == mapping["id"],
                    "原生会话历史身份不符"
                );
                first = false;
            }
            super::super::portable_context(&value)?;
            output.write_all(&line)?;
        }
        ensure!(!first, "原生历史为空");
        output.sync_all()?;
        let _ = app;
        put_reader(store, std::fs::File::open(&temporary)?, blobs)
    })();
    let _ = std::fs::remove_file(temporary);
    result
}
fn roots_safe(app: &Workbench, scope: &Scope, roots: &[&Path]) -> Result<()> {
    let item = app
        .store
        .entity("project", &scope.project)?
        .context("源项目缺失")?;
    let scratch = item["scratch_id"]
        .as_str()
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .map(|id| app.data.join("worktrees/projectless").join(id));
    for (index, root) in roots.iter().enumerate() {
        if !crate::workspace::paths_overlap(root, &app.data) {
            continue;
        }
        let projectless = scope.project == "projectless"
            && item["projectless"] == true
            && roots.len() == 1
            && scratch.as_deref() == Some(*root)
            && scope.root == *root;
        let managed = index == 0
            && !scope.thread.is_empty()
            && scope.root == *root
            && root.starts_with(app.data.join("worktrees"))
            && item["path"]
                .as_str()
                .is_some_and(|path| !crate::workspace::paths_overlap(Path::new(path), &app.data))
            && app
                .store
                .entity("thread", &scope.thread)?
                .is_some_and(|t| t["isolation"] == "worktree")
            && app
                .store
                .entity(
                    "worktree_binding",
                    &format!("{}:{}", scope.project, scope.thread),
                )?
                .is_some_and(|b| {
                    b["root"].as_str() == root.to_str()
                        && !matches!(b["status"].as_str(), Some("removed" | "archived"))
                });
        ensure!(
            projectless || managed,
            "迁移目录与宿主私有数据重叠；仅精确登记的项目外草稿或当前托管worktree例外"
        );
    }
    Ok(())
}
pub(super) async fn capture(app: &Workbench, thread: &str, op: &str) -> Result<Manifest> {
    let (item, scope, mapping, native) = super::super::current(app, thread).await?;
    let folders = crate::workspace::project_roots::scoped(app, &scope.project, &scope.root)?;
    let roots = folders.iter().map(|f| f.path.as_path()).collect::<Vec<_>>();
    roots_safe(app, &scope, &roots)?;
    crate::workspace::ensure_idle_paths(app, &roots).await?;
    crate::workspace::ensure_settled_git(app, &roots)?;
    let store = spool(app, "source", op)?;
    let mut blobs = BTreeMap::new();
    let rollout = rollout_blob(app, &mapping, &store, &mut blobs)?;
    let mut transcript = app.store.conversation_messages(thread)?;
    ensure!(transcript.len() <= 10000, "历史消息超过10000条");
    for message in &mut transcript {
        if let Some(o) = message.as_object_mut() {
            o.retain(|k, _| matches!(k.as_str(), "role" | "content" | "created_at"));
        }
    }
    let temp = store.join(id("transcript"));
    {
        let out = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        serde_json::to_writer(out, &transcript)?;
    }
    let transcript_hash = put_reader(&store, std::fs::File::open(&temp)?, &mut blobs)?;
    std::fs::remove_file(temp)?;
    let mut captured = Vec::new();
    for folder in folders {
        if std::fs::symlink_metadata(folder.path.join(".git")).is_ok() {
            captured.push(
                git_root(
                    app,
                    &folder.path,
                    &folder.id,
                    &scope.project,
                    op,
                    &store,
                    &mut blobs,
                    0,
                )
                .await?,
            );
        } else {
            ensure!(
                !(folder.path.join("HEAD").is_file() && folder.path.join("objects").is_dir()),
                "裸Git仓库请先检出工作树，不能作为普通目录复制私有配置"
            );
            let entries = directory(&folder.path, Some(&store), &mut blobs)?;
            let state = json!({"digest":sha(serde_json::to_vec(&entries)?.as_slice()),"excluded":".git/.ssh/.aws/auth/.env/host state"});
            captured.push(Root {
                id: folder.id,
                source: folder.path.to_string_lossy().into(),
                kind: "directory".into(),
                state,
                bundle: None,
                entries,
                submodules: Vec::new(),
            });
        }
    }
    let manifest = Manifest {
        protocol: 2,
        wire_stamp: stamp(),
        source_host: field(&crate::navigation::host_identity(app)?, "host_id")?.into(),
        source_thread: thread.into(),
        source_project: scope.project,
        source_native_id: field(&native["thread"], "id")?.into(),
        title: item["title"]
            .as_str()
            .unwrap_or("远程交接聊天")
            .chars()
            .take(80)
            .collect(),
        rollout,
        transcript: transcript_hash,
        roots: captured,
        blobs: blobs.into_values().collect(),
        message_count: transcript.len(),
    };
    validate(&manifest)?;
    verify(app, thread, op, &manifest).await?;
    Ok(manifest)
}
#[async_recursion::async_recursion]
async fn verify_root(app: &Workbench, r: &Root, project: &str) -> Result<()> {
    let path = Path::new(&r.source);
    ensure!(path.canonicalize()? == path, "源根目录已重定向");
    if r.kind == "git" {
        let observed = git_state(app, path, project).await?;
        for key in ["head", "index_tree", "working_tree"] {
            ensure!(observed[key] == r.state[key], "源Git状态已变化，请重新预览");
        }
        for sub in &r.submodules {
            verify_root(app, sub, project).await?;
        }
    } else {
        let observed = directory(path, None, &mut BTreeMap::new())?;
        ensure!(observed == r.entries, "源附加目录已变化，请重新预览");
    }
    Ok(())
}
pub(super) async fn verify(app: &Workbench, thread: &str, op: &str, m: &Manifest) -> Result<()> {
    // An upload's own durable lock deliberately blocks ordinary task startup.
    // Revalidation must recognize only that exact upload rather than clearing
    // the lock temporarily or bypassing another workflow/unknown-effect claim.
    if let Some(lock) = app.store.entity("remote_handoff_lock", thread)? {
        ensure!(
            lock["status"] == "completed"
                || lock["operation_id"] == op
                    && matches!(lock["status"].as_str(), Some("uploading" | "paused")),
            "另一个交接或未知原生影响仍未确认"
        );
    }
    if let Some(lock) = app.store.entity("workflow_lock", thread)? {
        ensure!(lock["status"] == "completed", "其他会话工作流尚未确认");
    }
    super::super::safe_progress(app, super::super::latest(app, thread)?.as_ref())?;
    let scope = Scope::resolve(app, &m.source_project, thread)?;
    crate::drafts::ensure_clean(app, &scope)?;
    ensure!(
        !app.store
            .entities("user_input")?
            .iter()
            .any(|v| v["thread_id"] == thread
                && matches!(
                    v["status"].as_str(),
                    Some("pending" | "delivering" | "sending" | "sent" | "unknown")
                )),
        "聊天有未确认补充输入"
    );
    let mapping = app
        .store
        .entity("kernel_thread", thread)?
        .context("原生聊天映射缺失")?;
    ensure!(mapping["id"] == m.source_native_id, "源原生聊天映射已变化");
    ensure!(
        scope.project == m.source_project && scope.root.to_str() == Some(&m.roots[0].source),
        "源聊天项目已变化"
    );
    let folders = crate::workspace::project_roots::scoped(app, &scope.project, &scope.root)?;
    let paths = folders.iter().map(|f| f.path.as_path()).collect::<Vec<_>>();
    roots_safe(app, &scope, &paths)?;
    crate::workspace::ensure_idle_paths(app, &paths).await?;
    crate::workspace::ensure_settled_git(app, &paths)?;
    ensure!(
        folders.len() == m.roots.len()
            && folders
                .iter()
                .zip(&m.roots)
                .all(|(a, b)| a.id == b.id && a.path.to_str() == Some(b.source.as_str())),
        "源项目授权目录已变化"
    );
    ensure!(
        digest_file(Path::new(field(&mapping, "rollout")?), MAX_BLOB)? == m.rollout,
        "源聊天历史已变化"
    );
    for r in &m.roots {
        verify_root(app, r, &m.source_project).await?;
    }
    Ok(())
}

#[cfg(test)]
mod security_tests {
    use super::*;
    #[tokio::test]
    async fn every_root_is_preflighted_before_spooling_and_only_exact_owned_scratch_is_exempt()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        std::fs::create_dir(&root)?;
        let app = Workbench::open(temp.path().join("data"), root)?;
        let scope = Scope::resolve(&app, "default", "")?;
        let parent = app.data.parent().unwrap();
        assert!(roots_safe(&app, &scope, &[&scope.root, parent]).is_err());
        assert!(roots_safe(&app, &scope, &[&scope.root, &app.data]).is_err());
        std::fs::create_dir_all(app.data.join("config"))?;
        assert!(roots_safe(&app, &scope, &[&scope.root, &app.data.join("config")]).is_err());
        assert!(!app.data.join("remote-handoff-stream").exists());
        crate::workspace::projectless(&app)?;
        let scratch = Scope::resolve(&app, "projectless", "")?;
        assert!(roots_safe(&app, &scratch, &[&scratch.root]).is_ok());
        assert!(roots_safe(&app, &scratch, &[&scratch.root, &app.data]).is_err());
        Ok(())
    }
}
