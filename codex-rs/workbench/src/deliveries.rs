//! Bounded before/after file discovery and scoped chat delivery actions.
use crate::{
    Workbench,
    runtime::RunContext,
    types::Permission,
    workspace::{Scope, project_roots},
};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{File, Metadata, OpenOptions},
    io::Read,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

const MAX_ENTRIES: usize = 30_000;
const HASH_BYTES: u64 = 32_000_000;
const TEXT_BYTES: usize = 32_000;
const MAX_TEXT_BYTES: usize = 1_000_000;
const MAX_CHANGES: usize = 200;
const DOWNLOAD_BYTES: u64 = 20_000_000;

#[derive(Serialize, Deserialize)]
struct Snapshot {
    fingerprint: String,
    files: BTreeMap<String, State>,
    limited: bool,
}
#[derive(Serialize, Deserialize)]
struct State {
    size: u64,
    stamp: String,
    digest: Option<String>,
    text: Option<String>,
}
fn stamp(metadata: &Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!(
            "{}:{}:{}:{}:{}:{}:{}",
            metadata.dev(),
            metadata.ino(),
            metadata.len(),
            metadata.mtime(),
            metadata.mtime_nsec(),
            metadata.ctime(),
            metadata.ctime_nsec()
        )
    }
    #[cfg(not(unix))]
    {
        format!(
            "{}:{:?}:{:?}",
            metadata.len(),
            metadata.modified(),
            metadata.created()
        )
    }
}
fn regular(path: &Path) -> Result<File> {
    ensure!(
        std::fs::symlink_metadata(path)?.is_file(),
        "交付物必须是普通文件"
    );
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    ensure!(file.metadata()?.is_file(), "交付物必须是普通文件");
    Ok(file)
}
fn scan(app: &Workbench, scope: &Scope) -> Result<Snapshot> {
    let fingerprint = project_roots::fingerprint(app, &scope.project, &scope.root)?;
    let mut snapshot = Snapshot {
        fingerprint,
        files: BTreeMap::new(),
        limited: false,
    };
    let start = Instant::now();
    let mut entries = 0;
    let mut hashed = 0;
    let mut text_bytes = 0;
    'roots: for folder in project_roots::scoped(app, &scope.project, &scope.root)? {
        let walker = walkdir::WalkDir::new(&folder.path)
            .max_depth(40)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() == 0
                    || (!entry.file_type().is_symlink()
                        && !matches!(
                            entry.file_name().to_str(),
                            Some(
                                ".git"
                                    | "node_modules"
                                    | "target"
                                    | ".venv"
                                    | "__pycache__"
                                    | ".agent-state"
                                    | ".agent-tmp"
                            )
                        )
                        && crate::policy::safe_path(
                            &folder.path,
                            &app.data,
                            entry.path().to_str().unwrap_or(""),
                            Permission::WorkspaceWrite,
                        )
                        .is_ok_and(|path| path == entry.path()))
            });
        for entry in walker {
            if entries >= MAX_ENTRIES || start.elapsed() >= Duration::from_secs(2) {
                snapshot.limited = true;
                break 'roots;
            }
            entries += 1;
            let Ok(entry) = entry else {
                snapshot.limited = true;
                continue;
            };
            if entry.file_type().is_dir() && entry.depth() == 40 {
                snapshot.limited = true;
            }
            if !entry.file_type().is_file() {
                continue;
            }
            let Some(relative) = entry
                .path()
                .strip_prefix(&folder.path)
                .ok()
                .and_then(|p| p.to_str())
            else {
                continue;
            };
            // Roots were resolved once and are revalidated after the scan. Avoid
            // repeating database/directory-grant lookups for every tree entry.
            let raw = if let Ok(relative) = entry.path().strip_prefix(&scope.root) {
                relative.to_string_lossy().into_owned()
            } else {
                format!("@root/{}/{relative}", folder.id)
            };
            if snapshot.files.contains_key(&raw) {
                continue;
            }
            let path = entry.path().to_path_buf();
            let Ok(mut file) = regular(&path) else {
                snapshot.limited = true;
                continue;
            };
            let metadata = file.metadata()?;
            let mut state = State {
                size: metadata.len(),
                stamp: stamp(&metadata),
                digest: None,
                text: None,
            };
            if metadata.len() <= 1_000_000 && hashed + metadata.len() <= HASH_BYTES {
                let mut bytes = Vec::new();
                (&mut file).take(1_000_001).read_to_end(&mut bytes)?;
                hashed += bytes.len() as u64;
                if bytes.len() as u64 != metadata.len()
                    || stamp(&file.metadata()?) != state.stamp
                    || path.canonicalize()? != path
                    || stamp(&std::fs::symlink_metadata(&path)?) != state.stamp
                {
                    snapshot.limited = true;
                    continue;
                }
                state.digest = Some(crate::types::sha(&bytes));
                if bytes.len() <= TEXT_BYTES
                    && text_bytes + bytes.len() <= MAX_TEXT_BYTES
                    && !bytes.contains(&0)
                    && let Ok(text) = String::from_utf8(bytes)
                    && text.lines().count() <= 1000
                {
                    text_bytes += text.len();
                    state.text = Some(text);
                }
            }
            snapshot.files.insert(raw, state);
        }
    }
    ensure!(
        project_roots::fingerprint(app, &scope.project, &scope.root)? == snapshot.fingerprint,
        "项目目录授权或身份已变化"
    );
    Ok(snapshot)
}
fn scope(ctx: &RunContext) -> Scope {
    Scope {
        project: ctx.request.workspace_id.clone(),
        thread: ctx.request.thread_id.clone(),
        root: ctx.root.clone(),
    }
}
pub async fn begin(ctx: &Arc<RunContext>) -> Result<()> {
    let ctx = ctx.clone();
    tokio::task::spawn_blocking(move || {
        let value = scan(&ctx.app, &scope(&ctx))
            .map(serde_json::to_value)
            .and_then(|v| Ok(v?))
            .unwrap_or_else(|_| json!({"unavailable":true}));
        ctx.app.store.put("delivery_baseline", &ctx.rid, value)
    })
    .await??;
    Ok(())
}
fn changed(a: &State, b: &State) -> bool {
    match (&a.digest, &b.digest) {
        (Some(a), Some(b)) => a != b,
        _ => a.stamp != b.stamp,
    }
}
fn collect(app: &Workbench, scope: &Scope, rid: &str) -> Result<Value> {
    let baseline: Snapshot = serde_json::from_value(
        app.store
            .entity("delivery_baseline", rid)?
            .ok_or_else(|| anyhow::anyhow!("本轮没有可用文件基线"))?,
    )?;
    let after = scan(app, scope)?;
    ensure!(
        baseline.fingerprint == after.fingerprint,
        "本轮项目目录授权或身份已变化"
    );
    let paths = baseline
        .files
        .keys()
        .chain(after.files.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut files = Vec::new();
    let mut changes = Vec::new();
    let mut limited = baseline.limited || after.limited;
    let mut diff_bytes = 0;
    for path in paths {
        let old = baseline.files.get(&path);
        let new = after.files.get(&path);
        let kind = match (old, new) {
            (Some(a), Some(b)) if changed(a, b) => "modified",
            (None, Some(_)) if !baseline.limited => "created",
            (Some(_), None) if !after.limited => "deleted",
            _ => continue,
        };
        if changes.len() >= MAX_CHANGES {
            limited = true;
            break;
        }
        let mut change = json!({"path":path,"kind":kind});
        let old_text = old.map(|s| s.text.as_deref()).unwrap_or(Some(""));
        let new_text = new.map(|s| s.text.as_deref()).unwrap_or(Some(""));
        if let (Some(a), Some(b)) = (old_text, new_text) {
            let diff = diffy::create_patch(a, b).to_string();
            if diff.len() <= 128_000 && diff_bytes + diff.len() <= 256_000 {
                diff_bytes += diff.len();
                let additions = diff.lines().skip(2).filter(|s| s.starts_with('+')).count();
                let deletions = diff.lines().skip(2).filter(|s| s.starts_with('-')).count();
                change["diff"] = json!(diff);
                change["additions"] = json!(additions);
                change["deletions"] = json!(deletions);
            }
        }
        if let Some(state) = new {
            files.push(json!({"path":path,"name":Path::new(&path).file_name().and_then(|s|s.to_str()).unwrap_or(&path),"size":state.size,"change":kind}));
        }
        changes.push(change);
    }
    Ok(
        json!({"version":1,"run_id":rid,"project_id":scope.project,"thread_id":scope.thread,"workspace":scope.root,"fingerprint":after.fingerprint,"files":files,"changes":changes,"limited":limited}),
    )
}
pub async fn finish(ctx: &Arc<RunContext>) -> Value {
    let ctx = ctx.clone();
    tokio::task::spawn_blocking(move || {
        let value = collect(&ctx.app, &scope(&ctx), &ctx.rid).unwrap_or_else(|_| json!({"version":1,"run_id":ctx.rid,"files":[],"changes":[],"limited":true,"notice":"文件清单不完整，部分路径未能核验。"}));
        ctx.app.store.put("run_delivery", &ctx.rid, value.clone())?;
        ctx.app.store.delete("delivery_baseline", &ctx.rid)?;
        Ok::<_, anyhow::Error>(value)
    }).await.ok().and_then(Result::ok).unwrap_or_else(|| json!({"version":1,"files":[],"changes":[],"limited":true}))
}
/// Every click resolves current authority; model text never grants file access.
pub fn target(
    app: &Workbench,
    scope: &Scope,
    query: &HashMap<String, String>,
    download: bool,
) -> Result<Value> {
    let raw = query
        .get("path")
        .ok_or_else(|| anyhow::anyhow!("缺少文件路径"))?;
    ensure!(
        !raw.is_empty() && raw.len() <= 4096 && !raw.contains('\0'),
        "文件路径无效"
    );
    ensure!(
        !regex::Regex::new(r"^[a-zA-Z][a-zA-Z0-9+.-]*:")?.is_match(raw),
        "文件入口不接受 URI 协议"
    );
    if let Some(rid) = query.get("run_id") {
        let run = app.store.run(rid)?;
        ensure!(
            run["request"]["workspace_id"] == scope.project
                && run["request"]["workspace"].as_str() == scope.root.to_str(),
            "原任务不属于当前项目目录"
        );
        ensure!(
            run["thread_id"] == scope.thread
                || app
                    .store
                    .conversation_messages(&scope.thread)?
                    .iter()
                    .any(|m| m["run_id"] == *rid),
            "原任务不属于当前聊天"
        );
        if let Some(delivery) = app.store.entity("run_delivery", rid)? {
            ensure!(
                delivery["fingerprint"].as_str()
                    == Some(project_roots::fingerprint(app, &scope.project, &scope.root)?.as_str()),
                "原任务的项目目录授权或身份已变化"
            );
        }
    }
    let path = project_roots::resolve(
        app,
        &scope.project,
        &scope.root,
        raw,
        Permission::WorkspaceWrite,
    )?;
    let raw = project_roots::display(app, &scope.project, &scope.root, &path)?;
    crate::workspace::reject_symlinks(app, scope, &raw)?;
    let mut file = regular(&path)?;
    let metadata = file.metadata()?;
    let fingerprint = project_roots::fingerprint(app, &scope.project, &scope.root)?;
    ensure!(
        path.canonicalize()? == path
            && stamp(&std::fs::symlink_metadata(&path)?) == stamp(&metadata),
        "文件路径读取期间已变化"
    );
    let version = crate::types::sha(stamp(&metadata).as_bytes());
    if let Some(expected) = query.get("version") {
        ensure!(*expected == version, "文件已变化，请重新打开后下载");
    }
    let size = metadata.len();
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut sample = Vec::new();
    (&mut file)
        .take(if download { DOWNLOAD_BYTES + 1 } else { 8192 })
        .read_to_end(&mut sample)?;
    ensure!(
        stamp(&file.metadata()?) == stamp(&metadata)
            && stamp(&std::fs::symlink_metadata(&path)?) == stamp(&metadata)
            && path.canonicalize()? == path
            && project_roots::fingerprint(app, &scope.project, &scope.root)? == fingerprint,
        "文件读取期间已变化"
    );
    let image = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp");
    let kind = if crate::artifacts::supported(name) && size <= crate::artifacts::FILE_LIMIT as u64 {
        "artifact"
    } else if image {
        "image"
    } else if size <= crate::workspace::TEXT_LIMIT as u64
        && !sample.contains(&0)
        && std::str::from_utf8(&sample)
            .err()
            .is_none_or(|e| e.error_len().is_none())
    {
        "text"
    } else {
        "binary"
    };
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "application/octet-stream",
    };
    let mut result =
        json!({"path":raw,"name":name,"size":size,"kind":kind,"version":version,"mime_type":mime});
    if download {
        ensure!(
            size <= DOWNLOAD_BYTES && sample.len() as u64 == size,
            "下载文件超过20000000字节限制或读取不完整"
        );
        result["data"] = json!(STANDARD.encode(sample));
    }
    Ok(result)
}
