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
    path::{Component, Path},
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) mod checks;
mod code_checks;
pub(crate) mod legacy_command_checks;
mod office_attempts;

/// A later successful assertion covers only the same command and expected output.
pub(crate) fn command_check_key(command: &Value, check: &Value) -> String {
    let mut predicate = check.clone();
    if let Some(paths) = check["paths"].as_array() {
        predicate["paths"] = json!(
            paths
                .iter()
                .filter_map(Value::as_str)
                .collect::<BTreeSet<_>>()
        );
    }
    let identity = json!([command, predicate]).to_string();
    format!("command_check:{}", crate::types::sha(identity.as_bytes()))
}

pub(crate) fn bound_command_key(command: &Value, check: &Value, driver_digest: &Value) -> String {
    let key = command_check_key(command, check);
    if let Some(digest) = driver_digest.as_str() {
        format!("{key}:{digest}")
    } else {
        key
    }
}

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
pub(crate) fn excluded_entry(name: &std::ffi::OsStr) -> bool {
    matches!(
        name.to_str(),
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
                        && !excluded_entry(entry.file_name())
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
/// Bind the foreground check to regular files under the current project grants.
pub(crate) fn versions(ctx: &RunContext, paths: &Value) -> Result<BTreeMap<String, String>> {
    let paths = paths
        .as_array()
        .filter(|ps| (1..=32).contains(&ps.len()))
        .ok_or_else(|| anyhow::anyhow!("交付校验需要 1 至 32 个文件"))?;
    let scope = scope(ctx);
    let mut versions = BTreeMap::new();
    let mut remaining = 64_000_000;
    for entry in paths {
        let raw = entry
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 4096)
            .ok_or_else(|| anyhow::anyhow!("交付路径无效"))?;
        ensure!(
            Path::new(raw)
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
            "需要项目相对路径"
        );
        crate::workspace::reject_symlinks(&ctx.app, &scope, raw)?;
        let path = scope.path(&ctx.app, raw)?;
        let file = regular(&path)?;
        let metadata = file.metadata()?;
        let size = metadata.len();
        ensure!(
            size > 0 && size <= remaining,
            "交付校验需要非空文件，合计不超过 64 MB"
        );
        let mut bytes = Vec::new();
        (&file).take(size + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == size
                && stamp(&std::fs::symlink_metadata(&path)?) == stamp(&metadata),
            "读取交付文件期间版本发生变化"
        );
        if crate::artifacts::extension(raw) == "pptx" {
            crate::artifacts::office_table_check::check(&bytes)?;
        }
        ensure!(
            versions
                .insert(
                    project_roots::display(&ctx.app, &scope.project, &scope.root, &path)?,
                    crate::types::sha(&bytes)
                )
                .is_none(),
            "交付路径重复"
        );
        remaining -= size;
    }
    Ok(versions)
}
pub async fn begin(ctx: &Arc<RunContext>) -> Result<()> {
    let ctx = ctx.clone();
    tokio::task::spawn_blocking(move || {
        let mut value = scan(&ctx.app, &scope(&ctx))
            .map(serde_json::to_value)
            .and_then(|v| Ok(v?))
            .unwrap_or_else(|_| json!({"unavailable":true}));
        // Preserve even empty original directories when reconciling a failed cleanup.
        if let Ok(entries) = ctx.root.read_dir()
            && let Ok(names) = entries
                .take(MAX_ENTRIES + 1)
                .map(|entry| entry.map(|e| e.file_name().to_string_lossy().into_owned()))
                .collect::<std::io::Result<Vec<_>>>()
            && names.len() <= MAX_ENTRIES
        {
            value["original_entries"] = json!(names);
        }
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
pub(crate) async fn preview(ctx: &Arc<RunContext>) -> Value {
    review_delivery(ctx, false).await
}

pub async fn finish(ctx: &Arc<RunContext>) -> Value {
    review_delivery(ctx, true).await
}

async fn review_delivery(ctx: &Arc<RunContext>, persist: bool) -> Value {
    let progress = ctx.progress.lock().await.clone();
    let receipt = progress.delivery_check.clone();
    // A caller-supplied exact file contract already specifies every expected byte.
    // It can be rechecked without a model round or a newer tool client.
    let exact_files: Option<BTreeMap<_, _>> = ctx
        .request
        .acceptance
        .iter()
        .map(|c| {
            (c["kind"] == "file_equals").then_some(())?;
            Some((
                c["path"].as_str()?.to_owned(),
                crate::types::sha(c["expected"].as_str()?.as_bytes()),
            ))
        })
        .collect();
    let (receipt, source) = match receipt {
        Some(receipt) => (Some(receipt), "tool"),
        None => (exact_files.filter(|files| !files.is_empty()), "file_equals"),
    };
    let ctx = ctx.clone();
    tokio::task::spawn_blocking(move || {
        let mut value = collect(&ctx.app, &scope(&ctx), &ctx.rid).unwrap_or_else(|_| json!({"version":1,"run_id":ctx.rid,"files":[],"changes":[],"limited":true,"notice":"文件清单不完整，部分路径未能核验。"}));
        if let Some(files) = receipt {
            let paths = json!(files.keys().collect::<Vec<_>>());
            let verified = !files.is_empty() && versions(&ctx, &paths).is_ok_and(|now| now == files);
            let changes = value["changes"].as_array();
            // A revision may verify unchanged inputs and earlier versions alongside its output.
            let scope_complete = verified && value["limited"] == false && changes.is_some_and(|changes|
                !changes.is_empty() && changes.iter().all(|c|
                    matches!(c["kind"].as_str(), Some("created" | "modified"))
                    && c["path"].as_str().is_some_and(|p| files.contains_key(p))));
            value["verification"] = json!({"status":if verified {"verified"} else {"unverified"},
                "source":source, "versions":files, "covers_changes":scope_complete});
            if scope_complete && !progress.failures.is_subset(&progress.probe_failures) {
                let baseline = ctx.app.store.entity("delivery_baseline", &ctx.rid)?;
                let recovered = if files.keys().all(|p| office_attempts::office_path(p)) {
                    let calls = ctx.app.store.calls(&ctx.rid)?;
                    office_attempts::superseded(&ctx.root, &progress, &files, &calls, baseline.as_ref().and_then(|v| v["original_entries"].as_array().map(Vec::as_slice)))
                } else {
                    let calls = ctx.app.store.code_closure_calls(&ctx.rid)?;
                    let evidence = code_checks::reconcile(&ctx, &progress, &files, &calls, baseline.as_ref());
                    let recovered = evidence.keys().cloned().collect();
                    if !evidence.is_empty() {
                        value["verification"]["recovered_checks"] = json!(evidence);
                    }
                    recovered
                };
                if !recovered.is_empty() {
                    value["verification"]["superseded_failures"] = json!(recovered);
                }
            }
        }
        if persist {
            ctx.app.store.put("run_delivery", &ctx.rid, value.clone())?;
            ctx.app.store.delete("delivery_baseline", &ctx.rid)?;
        }
        Ok::<_, anyhow::Error>(value)
    }).await.ok().and_then(Result::ok).unwrap_or_else(|| json!({"version":1,"files":[],"changes":[],"limited":true}))
}
fn authorized_delivery(
    app: &Workbench,
    scope: &Scope,
    rid: &str,
    fingerprint: &str,
) -> Result<(Value, Option<Value>)> {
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
                .any(|m| m["run_id"] == rid),
        "原任务不属于当前聊天"
    );
    let delivery = app.store.entity("run_delivery", rid)?;
    if let Some(delivery) = &delivery {
        ensure!(
            delivery["fingerprint"].as_str() == Some(fingerprint),
            "原任务的项目目录授权或身份已变化"
        );
    }
    Ok((run, delivery))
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
        .map(String::as_str)
        .ok_or_else(|| anyhow::anyhow!("缺少文件路径"))?;
    ensure!(
        !raw.is_empty() && raw.len() <= 4096 && !raw.contains('\0'),
        "文件路径无效"
    );
    ensure!(
        !regex::Regex::new(r"^[a-zA-Z][a-zA-Z0-9+.-]*:")?.is_match(raw),
        "文件入口不接受 URI 协议"
    );
    let fingerprint = project_roots::fingerprint(app, &scope.project, &scope.root)?;
    if let Some(rid) = query.get("run_id") {
        authorized_delivery(app, scope, rid, &fingerprint)?;
    }
    // A bare filename in prose has no saved location. Check the root of each
    // currently authorized folder, while recorded deliveries keep their path.
    let mut candidate = None;
    if !query.contains_key("run_id")
        && Path::new(raw).file_name().is_some_and(|name| name == raw)
        && matches!(
            Path::new(raw).components().next(),
            Some(Component::Normal(_))
        )
    {
        for folder in project_roots::scoped(app, &scope.project, &scope.root)? {
            let path = folder.path.join(raw);
            match std::fs::symlink_metadata(&path) {
                Ok(_) => {
                    ensure!(
                        candidate.is_none(),
                        "多个项目目录中存在同名文件，请使用完整路径"
                    );
                    candidate = Some(path);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            }
        }
        ensure!(
            candidate.is_some(),
            "项目目录中找不到此文件，请核对文件位置和项目目录"
        );
    }
    let path = project_roots::resolve(
        app,
        &scope.project,
        &scope.root,
        candidate
            .as_ref()
            .and_then(|path| path.to_str())
            .unwrap_or(raw),
        Permission::WorkspaceWrite,
    )?;
    ensure!(
        candidate
            .as_ref()
            .is_none_or(|candidate| candidate == &path),
        "文件名指向符号链接或路径已变化"
    );
    let raw = project_roots::display(app, &scope.project, &scope.root, &path)?;
    crate::workspace::reject_symlinks(app, scope, &raw)?;
    let mut file = regular(&path)?;
    let metadata = file.metadata()?;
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
    let expected_digest = query.get("verified_sha256");
    let limit = if download {
        DOWNLOAD_BYTES
    } else if expected_digest.is_some() {
        checks::RECEIPT_BYTES
    } else {
        8192
    };
    if download || expected_digest.is_some() {
        ensure!(size <= limit, "文件超过本次读取大小限制");
    }
    let mut sample = Vec::new();
    (&mut file)
        .take(if download || expected_digest.is_some() {
            size + 1
        } else {
            limit
        })
        .read_to_end(&mut sample)?;
    ensure!(
        stamp(&file.metadata()?) == stamp(&metadata)
            && stamp(&std::fs::symlink_metadata(&path)?) == stamp(&metadata)
            && path.canonicalize()? == path
            && project_roots::fingerprint(app, &scope.project, &scope.root)? == fingerprint,
        "文件读取期间已变化"
    );
    if let Some(expected) = expected_digest {
        ensure!(
            sample.len() as u64 == size && crate::types::sha(&sample) == *expected,
            "文件已变化，请刷新验收记录后查看当前版本"
        );
    }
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
