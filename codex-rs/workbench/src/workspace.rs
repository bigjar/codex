//! User-operated developer panels; never exposed as model tools.
use crate::{
    Workbench,
    types::{Permission, sha},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::io::AsyncReadExt;
pub mod environments;
mod file_search;
pub(crate) mod git_surface;
pub mod project_permissions;
pub mod project_roots;

/// Host-created private scratch; ordinary project POST/PATCH cannot forge it.
pub fn projectless(app: &Workbench) -> Result<Value> {
    if let Some(mut item) = app.store.entity("project", "projectless")? {
        project_roots::folders(app, &item)?;
        item["closed"] = json!(false);
        app.store.put("project", "projectless", item.clone())?;
        return Ok(item);
    }
    let id = uuid::Uuid::new_v4().to_string();
    let root = app.data.join("worktrees/projectless").join(&id);
    for dir in [
        app.data.join("worktrees"),
        app.data.join("worktrees/projectless"),
        root.clone(),
    ] {
        if let Ok(metadata) = std::fs::symlink_metadata(&dir) {
            ensure!(
                metadata.is_dir() && !metadata.is_symlink(),
                "无项目目录父路径被重定向"
            );
        } else {
            std::fs::create_dir(&dir)?;
        }
        ensure!(dir.canonicalize()? == dir, "无项目目录路径不一致");
    }
    let item = json!({"id":"projectless","scratch_id":id,"path":root,"name":"无项目聊天","projectless":true,"folders":[{"id":"primary","path":root}],"primary_folder_id":"primary","pinned":false,"closed":false,"available":true,"section":"","description":"独立私有草稿目录，不继承项目文件和指令"});
    app.store.put("project", "projectless", item.clone())?;
    Ok(item)
}

pub const TEXT_LIMIT: usize = 1_000_000;
pub fn paths_overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}
pub fn ensure_settled_git(app: &Workbench, roots: &[&Path]) -> Result<()> {
    for kind in ["git_operation", "worktree_operation", "workflow_operation"] {
        for record in app.store.entities(kind)? {
            if !matches!(record["status"].as_str(), Some("executing" | "unknown")) {
                continue;
            }
            let paths = [
                &record["checkout_root"],
                &record["root"],
                &record["preview"]["snapshot"]["checkout"],
                &record["preview"]["from"],
                &record["preview"]["project_source"],
                &record["worktree"]["root"],
            ];
            ensure!(
                !paths
                    .iter()
                    .filter_map(|v| v.as_str())
                    .any(|p| roots.iter().any(|root| paths_overlap(root, Path::new(p)))),
                "仓库存在未确认{kind}操作 {}，请先核对回执，禁止绕过重放",
                record["id"]
            );
        }
    }
    Ok(())
}
pub async fn ensure_idle_paths(app: &Workbench, roots: &[&Path]) -> Result<()> {
    for summary in app.store.active_runs()? {
        let run = app.store.run(summary["id"].as_str().unwrap_or(""))?;
        for key in ["workspace", "workspace_source"] {
            if let Some(path) = run["request"][key].as_str() {
                ensure!(
                    !roots
                        .iter()
                        .any(|root| paths_overlap(root, Path::new(path))),
                    "相关仓库正在运行"
                );
            }
        }
        if let Some(root) = run["request"]["workspace"].as_str() {
            let granted = project_roots::scoped(
                app,
                run["request"]["workspace_id"].as_str().unwrap_or(""),
                Path::new(root),
            )?;
            ensure!(
                !granted
                    .iter()
                    .any(|folder| roots.iter().any(|root| paths_overlap(root, &folder.path))),
                "相关项目目录正在运行"
            );
        }
    }
    for ctx in app.runtime.active.lock().await.values() {
        let granted = project_roots::scoped(app, &ctx.request.workspace_id, &ctx.root)?;
        let temporary = app.runtime.permissions.snapshot(ctx)?;
        ensure!(
            !roots.iter().any(|root| temporary
                .paths
                .iter()
                .any(|grant| paths_overlap(root, &grant.path))),
            "相关额外授权目录仍在运行，请等待或撤销权限"
        );
        ensure!(
            !roots.iter().any(|root| granted
                .iter()
                .any(|folder| paths_overlap(root, &folder.path))),
            "相关仓库仍在收尾，请等待"
        );
    }
    for root in roots {
        ensure!(
            !app.terminals.has_root(root).await,
            "相关仓库仍有交互终端，请先结束"
        );
    }
    let jobs = app
        .runtime
        .jobs
        .lock()
        .await
        .values()
        .cloned()
        .collect::<Vec<_>>();
    for job in jobs {
        // Completed jobs retain their output after their project is removed.
        // They no longer hold directory authority or block unrelated reviews.
        if job.result.lock().await.is_some() {
            continue;
        }
        let granted = project_roots::scoped(app, &job.ctx.request.workspace_id, &job.ctx.root)?;
        let temporary = app.runtime.permissions.snapshot(&job.ctx)?;
        ensure!(
            !roots.iter().any(|root| temporary
                .paths
                .iter()
                .any(|grant| paths_overlap(root, &grant.path))),
            "相关额外授权目录仍有后台命令，请先停止或撤销权限"
        );
        if roots.iter().any(|root| {
            granted
                .iter()
                .any(|folder| paths_overlap(root, &folder.path))
        }) {
            ensure!(
                job.result.lock().await.is_some(),
                "相关仓库仍有后台命令，请先停止"
            );
        }
    }
    Ok(())
}
#[derive(Clone)]
pub struct Scope {
    pub project: String,
    pub thread: String,
    pub root: PathBuf,
}
impl Scope {
    pub fn resolve(app: &Workbench, project_id: &str, thread_id: &str) -> Result<Self> {
        let project = app
            .store
            .entity("project", project_id)?
            .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
        ensure!(project["closed"] != true, "项目已关闭");
        let source = PathBuf::from(project["path"].as_str().unwrap_or("")).canonicalize()?;
        let mut root = source.clone();
        if !thread_id.is_empty() {
            let thread = app
                .store
                .entity("thread", thread_id)?
                .ok_or_else(|| anyhow::anyhow!("会话不存在"))?;
            ensure!(
                thread["workspace_id"] == project_id
                    && thread["role"].is_null()
                    && thread["archived"] != true,
                "会话不属于当前可用项目"
            );
            if thread["isolation"] == "worktree" {
                let key = format!("{project_id}:{thread_id}");
                let binding = app
                    .store
                    .entity("worktree_binding", &key)?
                    .ok_or_else(|| anyhow::anyhow!("独立工作目录尚未创建"))?;
                ensure!(binding["status"] != "removed", "独立工作目录已移除");
                root = crate::worktrees::bound_root(app, &binding, &source)?;
            }
        }
        ensure!(root.is_dir(), "工作目录不存在");
        Ok(Self {
            project: project_id.into(),
            thread: thread_id.into(),
            root,
        })
    }
    pub(crate) fn writable(&self, app: &Workbench, body: &Value) -> Result<()> {
        ensure!(
            body["root"].as_str() == self.root.to_str(),
            "工作目录已变化，请重新打开面板"
        );
        let roots = project_roots::scoped(app, &self.project, &self.root)?;
        ensure!(
            !app.store.runs(None)?.iter().any(|run| matches!(
                run["status"].as_str(),
                Some("running" | "waiting")
            ) && run["request"]["workspace"]
                .as_str()
                .is_none_or(|root| project_roots::scoped(
                    app,
                    run["request"]["workspace_id"].as_str().unwrap_or(""),
                    Path::new(root)
                )
                .map_or(true, |other| other
                    .iter()
                    .any(|a| roots.iter().any(|b| paths_overlap(&a.path, &b.path)))))),
            "模型正在运行，请等待任务结束后操作"
        );
        Ok(())
    }
    pub fn path(&self, app: &Workbench, raw: &str) -> Result<PathBuf> {
        ensure!(
            !raw.is_empty() && !Path::new(raw).is_absolute(),
            "请输入项目相对路径"
        );
        project_roots::resolve(
            app,
            &self.project,
            &self.root,
            raw,
            Permission::WorkspaceWrite,
        )
    }
}
fn read_text(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    ensure!(file.metadata()?.is_file(), "请选择普通文件");
    let mut bytes = Vec::new();
    file.take((TEXT_LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= TEXT_LIMIT, "文件超过 1 MB，请使用外部编辑器");
    ensure!(!bytes.contains(&0), "二进制文件不能编辑");
    std::str::from_utf8(&bytes)?;
    Ok(bytes)
}
pub fn file_view(app: &Workbench, scope: &Scope, raw: &str) -> Result<Value> {
    if raw == "@root" {
        return Ok(
            json!({"type":"directory","path":raw,"root":scope.root,"entries":project_roots::scoped(app,&scope.project,&scope.root)?.into_iter().map(|folder|json!({"name":folder.path.file_name().unwrap_or_default().to_string_lossy(),"path":format!("@root/{}",folder.id),"directory":true})).collect::<Vec<_>>()}),
        );
    }
    let path = scope.path(app, raw)?;
    if path.is_dir() {
        let mut entries = Vec::new();
        let mut limited = false;
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            let raw = project_roots::display(app, &scope.project, &scope.root, &entry.path())?;
            let Ok(resolved) = scope.path(app, &raw) else {
                continue;
            };
            if entries.len() >= 1000 {
                limited = true;
                break;
            }
            entries.push(json!({"name":entry.file_name().to_string_lossy(), "path":raw, "directory":resolved.is_dir()}));
        }
        if raw == "." {
            for folder in project_roots::scoped(app, &scope.project, &scope.root)?
                .into_iter()
                .skip(1)
            {
                entries.push(json!({"name":format!("附加 · {}",folder.path.file_name().unwrap_or_default().to_string_lossy()),"path":format!("@root/{}",folder.id),"directory":true,"additional_root":true}));
            }
        }
        entries.sort_by_key(|entry| {
            (
                entry["directory"] != true,
                entry["name"].as_str().unwrap_or("").to_lowercase(),
            )
        });
        return Ok(
            json!({"type":"directory", "path":raw, "root":scope.root, "entries":entries, "limited":limited}),
        );
    }
    let bytes = read_text(&path)?;
    Ok(
        json!({"type":"file", "path":raw, "root":scope.root, "version":sha(&bytes), "content":String::from_utf8(bytes)?}),
    )
}
pub(crate) fn reject_symlinks(app: &Workbench, scope: &Scope, raw: &str) -> Result<()> {
    let folders = project_roots::scoped(app, &scope.project, &scope.root)?;
    let (root, relative) = if let Some(value) = raw.strip_prefix("@root/") {
        let (id, path) = value.split_once('/').unwrap_or((value, "."));
        (
            &folders
                .iter()
                .find(|f| f.id == id)
                .ok_or_else(|| anyhow::anyhow!("目录授权无效"))?
                .path,
            path,
        )
    } else {
        (&scope.root, raw)
    };
    let mut cursor = root.to_path_buf();
    for part in Path::new(relative).components() {
        cursor.push(part);
        if let Ok(meta) = std::fs::symlink_metadata(&cursor) {
            ensure!(!meta.file_type().is_symlink(), "软链接文件仅可查看");
        }
    }
    Ok(())
}
fn save_file(app: &Workbench, scope: &Scope, body: &Value) -> Result<Value> {
    let raw = body["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少文件路径"))?;
    let path = scope.path(app, raw)?;
    reject_symlinks(app, scope, raw)?;
    let content = body["content"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少文件内容"))?;
    ensure!(
        content.len() <= TEXT_LIMIT && !content.contains('\0'),
        "内容超过 1 MB 或包含二进制字符"
    );
    let creating = body["create"] == true;
    let original = if creating {
        ensure!(
            std::fs::symlink_metadata(&path).is_err(),
            "文件已存在，请打开后编辑"
        );
        None
    } else {
        let bytes = read_text(&path)?;
        ensure!(
            body["version"].as_str() == Some(sha(&bytes).as_str()),
            "文件已被其他操作修改；草稿已保留，请重新读取后合并"
        );
        Some(bytes)
    };
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("文件路径无效"))?;
    ensure!(parent.is_dir(), "父目录不存在");
    let temporary = parent.join(format!(".workbench-save-{}", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        if original.is_some() {
            std::fs::set_permissions(&temporary, std::fs::metadata(&path)?.permissions())?;
        }
        // Recheck immediately before replacing; no forced overwrite on conflict.
        ensure!(scope.path(app, raw)? == path, "文件路径已变化");
        reject_symlinks(app, scope, raw)?;
        if let Some(bytes) = original {
            ensure!(
                read_text(&path)? == bytes,
                "文件已被其他操作修改；草稿已保留，请重新读取后合并"
            );
            std::fs::rename(&temporary, &path)?;
        } else {
            std::fs::hard_link(&temporary, &path)?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(temporary);
    result?;
    file_view(app, scope, raw)
}

// Bounded, credential-free Git subprocesses, literal pathspecs, no hooks/textconv/external diff.
pub(crate) async fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    git_with(root, args, None, None).await
}
pub(crate) async fn git_with(
    root: &Path,
    args: &[&str],
    index: Option<&Path>,
    input: Option<&[u8]>,
) -> Result<Vec<u8>> {
    use tokio::io::AsyncWriteExt;
    let mut command = tokio::process::Command::new("git");
    command.env_clear();
    for key in ["PATH", "HOME", "USER", "TMPDIR", "SystemRoot", "WINDIR"] {
        if let Ok(value) = std::env::var(key) {
            command.env(key, value);
        }
    }
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "--no-pager",
            "--literal-pathspecs",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(args)
        .current_dir(root)
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    command.stdin(if input.is_some() {
        std::process::Stdio::piped()
    } else {
        std::process::Stdio::null()
    });
    let mut child = command.spawn()?;
    let stdin = child.stdin.take();
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("Git 输出不可用"))?
        .take(2_000_001);
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| anyhow::anyhow!("Git 错误输出不可用"))?
        .take(16_001);
    let work = async {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let write = async {
            if let (Some(mut stdin), Some(input)) = (stdin, input) {
                stdin.write_all(input).await?;
                stdin.shutdown().await?;
            }
            Ok::<_, std::io::Error>(())
        };
        tokio::try_join!(
            stdout.read_to_end(&mut out),
            stderr.read_to_end(&mut err),
            write
        )?;
        ensure!(
            out.len() <= 2_000_000 && err.len() <= 16_000,
            "Git 输出过大，请缩小变更范围"
        );
        let status = child.wait().await?;
        ensure!(
            status.success(),
            "Git 操作失败：{}",
            String::from_utf8_lossy(&err)
        );
        Ok(out)
    };
    tokio::time::timeout(std::time::Duration::from_secs(15), work).await?
}
pub(crate) async fn git_status(app: &Workbench, scope: &Scope) -> Result<Value> {
    let top = git(&scope.root, &["rev-parse", "--show-toplevel"]).await?;
    ensure!(
        PathBuf::from(String::from_utf8(top)?.trim()).canonicalize()? == scope.root,
        "请打开 Git 仓库根目录"
    );
    let raw = git(
        &scope.root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
        ],
    )
    .await?;
    let branch = git(&scope.root, &["symbolic-ref", "--short", "HEAD"])
        .await
        .ok()
        .map(|v| String::from_utf8_lossy(&v).trim().to_string())
        .unwrap_or_else(|| "detached HEAD".into());
    let mut files = Vec::new();
    let mut hidden = 0;
    for record in raw.split(|byte| *byte == 0).filter(|part| part.len() >= 4) {
        let Ok(path) = std::str::from_utf8(&record[3..]) else {
            hidden += 1;
            continue;
        };
        if scope.path(app, path).is_err() {
            hidden += 1;
            continue;
        }
        let x = char::from(record[0]);
        let y = char::from(record[1]);
        files.push(json!({"path":path,"index":x.to_string(),"worktree":y.to_string(),"untracked":x=='?',"conflict":x=='U'||y=='U'||(x=='A'&&y=='A')||(x=='D'&&y=='D')}));
    }
    Ok(json!({"root":scope.root,"branch":branch,"files":files,"hidden":hidden}))
}
async fn git_summary(app: &Workbench, scope: &Scope) -> Result<Value> {
    let status = git_status(app, scope).await?;
    let has_head = git(&scope.root, &["rev-parse", "--verify", "HEAD"])
        .await
        .is_ok();
    let mut args = vec![
        "diff",
        "--numstat",
        "-z",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
    ];
    args.push(if has_head { "HEAD" } else { "--cached" });
    args.push("--");
    let raw = git(&scope.root, &args).await?;
    let mut additions = 0_u64;
    let mut deletions = 0_u64;
    let mut binary = 0_u64;
    for record in raw.split(|byte| *byte == 0).filter(|part| !part.is_empty()) {
        let mut fields = record.splitn(3, |byte| *byte == b'\t');
        let (Some(added), Some(removed), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(path) = std::str::from_utf8(path) else {
            continue;
        };
        if scope.path(app, path).is_err() {
            continue;
        }
        if added == b"-" || removed == b"-" {
            binary += 1;
            continue;
        }
        additions += std::str::from_utf8(added)?.parse::<u64>()?;
        deletions += std::str::from_utf8(removed)?.parse::<u64>()?;
    }
    let files = status["files"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    Ok(
        json!({"root":scope.root,"branch":status["branch"],"files":files.len(),"additions":additions,"deletions":deletions,"binary_files":binary,"untracked_files":files.iter().filter(|file|file["untracked"]==true).count(),"hidden":status["hidden"],"basis":if has_head{"head"}else{"index"}}),
    )
}
pub(crate) async fn diff(app: &Workbench, scope: &Scope, raw: &str, staged: bool) -> Result<Value> {
    let selected = scope.path(app, raw)?;
    let status = git_status(app, scope).await?;
    let item = status["files"]
        .as_array()
        .and_then(|a| a.iter().find(|v| v["path"] == raw));
    let head = git(&scope.root, &["rev-parse", "--verify", "HEAD"])
        .await
        .unwrap_or_default();
    let unstaged = git(
        &scope.root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--",
            raw,
        ],
    )
    .await?;
    let indexed = git(
        &scope.root,
        &[
            "diff",
            "--cached",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--",
            raw,
        ],
    )
    .await?;
    let mut text = String::from_utf8_lossy(if staged { &indexed } else { &unstaged }).into_owned();
    let mut current = Vec::new();
    if selected.is_file() {
        // Hash even non-UTF8/binary data to detect stale staging requests.
        std::fs::File::open(&selected)?
            .take((TEXT_LIMIT + 1) as u64)
            .read_to_end(&mut current)?;
        ensure!(
            current.len() <= TEXT_LIMIT,
            "文件超过 1 MB，请使用外部 Git 工具"
        );
    }
    if !staged && item.is_some_and(|v| v["untracked"] == true) {
        text = if current.contains(&0) || std::str::from_utf8(&current).is_err() {
            "Binary file (untracked)".into()
        } else {
            let content = std::str::from_utf8(&current)?;
            let lines: Vec<_> = content.lines().collect();
            format!(
                "diff --git a/{raw} b/{raw}\nnew file\n--- /dev/null\n+++ b/{raw}\n@@ -0,0 +1,{} @@\n{}",
                lines.len(),
                lines
                    .iter()
                    .map(|line| format!("+{line}\n"))
                    .collect::<String>()
            )
        };
    }
    let digest = sha(&[
        head,
        item.cloned()
            .unwrap_or(Value::Null)
            .to_string()
            .into_bytes(),
        unstaged,
        indexed,
        current,
        vec![u8::from(staged)],
    ]
    .concat());
    let comments: Vec<_> = app
        .store
        .entities("review_comment")?
        .into_iter()
        .filter(|v| {
            v["project"] == scope.project
                && v["root"].as_str() == scope.root.to_str()
                && v["path"] == raw
                && v["staged"] == staged
                && v["source_id"].is_null()
        })
        .map(|mut v| {
            v["stale"] = json!(v["digest"] != digest);
            v
        })
        .collect();
    let hunks =
        crate::git_review::hunks(&text, &digest, item.is_some_and(|v| v["untracked"] == true));
    Ok(
        json!({"hunks":hunks,"root":scope.root,"path":raw,"staged":staged,"diff":text,"digest":digest,"status":status,"comments":comments,"conflict":item.is_some_and(|v|v["conflict"]==true)}),
    )
}
pub(crate) fn has_anchor(diff: &str, side: &str, target: u64) -> bool {
    let Ok(hunk) = regex::Regex::new(r"^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@") else {
        return false;
    };
    let mut old = 0;
    let mut new = 0;
    let mut inside = false;
    for line in diff.lines() {
        if let Some(captures) = hunk.captures(line) {
            old = captures[1].parse().unwrap_or(0);
            new = captures[2].parse().unwrap_or(0);
            inside = true;
            continue;
        }
        if line.starts_with("diff ") || line.starts_with("--- ") || line.starts_with("+++ ") {
            inside = false;
            continue;
        }
        if !inside {
            continue;
        }
        match line.as_bytes().first() {
            Some(b'+') => {
                if side == "new" && new == target {
                    return true;
                }
                new += 1;
            }
            Some(b'-') => {
                if side == "old" && old == target {
                    return true;
                }
                old += 1;
            }
            Some(b' ') => {
                if (side == "new" && new == target) || (side == "old" && old == target) {
                    return true;
                }
                new += 1;
                old += 1;
            }
            _ => {}
        }
    }
    false
}
pub async fn handle(
    app: Arc<Workbench>,
    method: &str,
    project: &str,
    parts: &[&str],
    query: &HashMap<String, String>,
    body: Value,
) -> Result<Value> {
    let _gate = app.configuration_gate.acquire().await?;
    let tid = query
        .get("thread_id")
        .map(String::as_str)
        .or_else(|| body["thread_id"].as_str())
        .unwrap_or("");
    let mut scope = Scope::resolve(&app, project, tid)?;
    if matches!(parts.first(), Some(&"git" | &"forge"))
        && let Some(root) = query
            .get("repository_root")
            .map(String::as_str)
            .or_else(|| body["repository_root"].as_str())
            .filter(|root| !root.is_empty())
    {
        scope = git_surface::select(&app, &scope, root).await?;
    }
    if method == "GET" && matches!(parts, ["file-target"] | ["file-download"]) {
        return crate::deliveries::target(&app, &scope, query, parts == ["file-download"]);
    }
    if matches!(
        (method, parts),
        ("GET", ["delivery-checks"]) | ("POST", ["delivery-checks", "retry"])
    ) {
        let (rid, retry) = if method == "POST" {
            (
                body["run_id"].as_str(),
                Some(
                    body["check_id"]
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("缺少验收项"))?
                        .to_owned(),
                ),
            )
        } else {
            (query.get("run_id").map(String::as_str), None)
        };
        let rid = rid
            .filter(|id| !id.is_empty())
            .ok_or_else(|| anyhow::anyhow!("缺少任务编号"))?
            .to_owned();
        let app = app.clone();
        return tokio::task::spawn_blocking(move || {
            crate::deliveries::checks::inspect(&app, &scope, &rid, retry.as_deref())
        })
        .await?;
    }
    if let ["artifacts", "sessions", rest @ ..] = parts {
        return crate::artifacts::sessions::handle(&app, &scope, method, rest, &body);
    }
    if let ["artifacts", "latex", rest @ ..] = parts {
        let query_body = serde_json::to_value(query)?;
        // The handler captures/claims the immutable snapshot and returns a job;
        // its spawned dependency I/O and compiler never hold this short gate.
        return crate::artifacts::latex::handle(
            app.clone(),
            &scope,
            method,
            rest,
            if method == "GET" { &query_body } else { &body },
        )
        .await;
    }
    if let ["artifacts", "office", rest @ ..] = parts {
        let query_body = serde_json::to_value(query)?;
        if method == "POST" && matches!(rest, ["jobs", _, "cleanup"]) {
            scope.writable(&app, &body)?;
            ensure!(body["reviewed"] == true, "请核对私有挂载清理范围");
            drop(_gate);
            return crate::artifacts::office_render::handle(app, &scope, method, rest, &body).await;
        }
        return crate::artifacts::office_render::handle(
            app.clone(),
            &scope,
            method,
            rest,
            if method == "GET" { &query_body } else { &body },
        )
        .await;
    }
    if let ["artifacts", "history", rest @ ..] = parts {
        let query_body = serde_json::to_value(query)?;
        return crate::artifacts::revisions::handle(
            &app,
            &scope,
            method,
            rest,
            if method == "GET" { &query_body } else { &body },
        );
    }
    let path = query.get("path").map(String::as_str).unwrap_or(".");
    match (method, parts) {
        (_, ["drafts", "artifact", rest @ ..]) => {
            let query_body = serde_json::to_value(query)?;
            crate::drafts::artifact::handle(
                &app,
                &scope,
                method,
                rest,
                if method == "GET" { &query_body } else { &body },
            )
        }
        ("GET", ["editor-target"]) => crate::external_editor::target(&app, &scope, query),
        (_, ["environment", rest @ ..]) => {
            environments::handle(app.clone(), &scope, method, rest, &body).await
        }
        ("POST", ["artifacts", "calculate"]) => crate::artifacts::calculate(&app, &scope, &body),
        ("GET", ["artifacts"]) => crate::artifacts::view(&app, &scope, path),
        ("PUT", ["artifacts"]) => {
            scope.writable(&app, &body)?;
            crate::artifacts::save(&app, &scope, &body)
        }
        ("POST", ["artifacts", "export"]) => {
            scope.writable(&app, &body)?;
            crate::artifacts::export(&app, &scope, &body)
        }
        ("POST", ["attachments"]) => crate::attachments::create(&app, &scope, &body).await,
        ("POST", ["attachments", "selection"]) => {
            crate::attachments::selection(&app, &scope, &body).await
        }
        ("POST", ["attachments", "cleanup"]) => crate::attachments::cleanup(&app, &scope, &body),
        ("GET", ["attachments", id]) => crate::attachments::preview(&app, &scope, id),
        ("GET", ["attachments", id, "metadata"]) => crate::attachments::metadata(&app, &scope, id),
        (_, ["drafts", kind]) => crate::drafts::handle(&app, &scope, method, kind, &body),
        ("GET", ["files", "search"]) => {
            let worker = app.clone();
            let target = scope.clone();
            let query = query.clone();
            tokio::task::spawn_blocking(move || file_search::search(&worker, &target, &query))
                .await?
        }
        ("GET", ["files"]) => {
            let mut result = file_view(&app, &scope, path)?;
            result["project_fingerprint"] = json!(project_roots::fingerprint(
                &app,
                &scope.project,
                &scope.root
            )?);
            Ok(result)
        }
        ("PUT", ["files"]) => {
            scope.writable(&app, &body)?;
            let mut result = save_file(&app, &scope, &body)?;
            result["project_fingerprint"] = json!(project_roots::fingerprint(
                &app,
                &scope.project,
                &scope.root
            )?);
            Ok(result)
        }
        ("GET", ["git"]) => git_status(&app, &scope).await,
        ("GET", ["git", "repositories"]) => git_surface::repositories(&app, &scope).await,
        ("GET", ["git", "review-status"]) => git_surface::status(&app, &scope).await,
        ("GET", ["git", "review-file"]) => {
            crate::git_review::file_content(&app, &scope, query).await
        }
        ("GET", ["git", "review-diff"]) => {
            crate::git_review::review_diff(&app, &scope, query).await
        }
        ("POST", ["git", "init"]) => {
            scope.writable(&app, &body)?;
            git_surface::init(&app, &scope, &body).await
        }
        ("POST", ["git", "revert"]) => {
            scope.writable(&app, &body)?;
            crate::git_review::revert(&app, &scope, &body).await
        }
        ("GET", ["git", "summary"]) => git_summary(&app, &scope).await,
        (_, ["git", "delivery", rest @ ..]) => {
            crate::git_delivery::handle(&app, &scope, method, rest, &body).await
        }
        (_, ["forge", rest @ ..]) => {
            crate::forge::handle(&app, &scope, method, rest, query, &body).await
        }
        (_, ["media", rest @ ..]) => {
            // Media takes a short preparation gate itself; holding this permit
            // through provider I/O would block receipt reads and cancellation.
            drop(_gate);
            crate::media::handle(&app, method, &scope, rest, &body).await
        }
        ("POST", ["dictation"]) => {
            drop(_gate);
            crate::media::dictation(&app, method, &scope, &body).await
        }
        ("GET", ["git", "diff"]) => {
            diff(
                &app,
                &scope,
                path,
                query.get("staged").is_some_and(|v| v == "true"),
            )
            .await
        }
        ("POST", ["git", "hunk"]) => {
            scope.writable(&app, &body)?;
            crate::git_review::stage_hunk(&app, &scope, &body).await
        }
        (_, ["git", "sources", rest @ ..]) => {
            crate::git_review::handle(&app, &scope, method, rest, query, &body).await
        }
        ("GET", ["git", "refs"]) => crate::git_review::refs(&app, &scope).await,
        ("POST", ["git", "stage"]) => {
            scope.writable(&app, &body)?;
            let path = body["path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("缺少文件路径"))?;
            let staged = body["staged"] == true;
            let preview = diff(&app, &scope, path, staged).await?;
            ensure!(
                preview["digest"] == body["digest"] && body["digest"].is_string(),
                "Git 差异已变化，请刷新后重试"
            );
            ensure!(preview["conflict"] != true, "请先处理文件合并冲突");
            ensure!(
                preview["status"]["files"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v["path"] == path)),
                "文件没有变更"
            );
            if staged {
                if git(&scope.root, &["rev-parse", "--verify", "HEAD"])
                    .await
                    .is_ok()
                {
                    git(&scope.root, &["restore", "--staged", "--", path]).await?;
                } else {
                    git(&scope.root, &["rm", "--cached", "--", path]).await?;
                }
            } else {
                git(&scope.root, &["add", "-A", "--", path]).await?;
            }
            git_status(&app, &scope).await
        }
        ("POST", ["git", "comments"]) => {
            let path = body["path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("缺少文件路径"))?;
            let preview = if let Some(id) = body["source_id"].as_str() {
                crate::git_review::preview(&app, &scope, id, path).await?
            } else {
                diff(&app, &scope, path, body["staged"] == true).await?
            };
            ensure!(
                body["root"] == preview["root"] && body["digest"] == preview["digest"],
                "Git 差异已变化，请刷新后添加意见"
            );
            ensure!(
                preview["limited"] != true,
                "PR 文本补丁不完整，请在 GitHub 查看后评审"
            );
            let text = body["text"]
                .as_str()
                .filter(|v| !v.trim().is_empty() && v.len() <= 8000)
                .ok_or_else(|| anyhow::anyhow!("评审意见须为 1–8000 字节"))?;
            let line = body["line"]
                .as_u64()
                .filter(|v| *v > 0 && *v <= 10_000_000)
                .ok_or_else(|| anyhow::anyhow!("评审行号无效"))?;
            ensure!(
                matches!(body["side"].as_str(), Some("old" | "new")),
                "评审行侧无效"
            );
            ensure!(
                has_anchor(
                    preview["diff"].as_str().unwrap_or(""),
                    body["side"].as_str().unwrap_or(""),
                    line
                ),
                "评审行不在当前差异中"
            );
            let id = crate::types::id("comment");
            let comment = json!({"id":id,"project":project,"root":scope.root,"path":path,"digest":body["digest"],"staged":body["staged"]==true,"source_id":body["source_id"],"line":line,"side":body["side"],"text":text.trim(),"created_at":crate::types::now()});
            app.store.put("review_comment", &id, comment.clone())?;
            Ok(comment)
        }
        ("DELETE", ["git", "comments", id]) => {
            let comment = app
                .store
                .entity("review_comment", id)?
                .ok_or_else(|| anyhow::anyhow!("评审意见不存在"))?;
            ensure!(
                comment["project"] == scope.project
                    && comment["root"].as_str() == scope.root.to_str(),
                "评审意见不属于当前目录"
            );
            app.store.delete("review_comment", id)?;
            Ok(json!({"deleted":true}))
        }
        (_, ["terminals", rest @ ..]) => {
            if method != "GET" && method != "DELETE" {
                scope.writable(&app, &body)?;
            }
            app.terminals
                .handle(&scope, method, rest, query, &body)
                .await
        }
        _ => anyhow::bail!("开发面板接口不存在"),
    }
}
