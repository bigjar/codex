//! Immutable review identities and index-only user actions.
use crate::{
    Workbench,
    types::{now, sha},
    workspace::{Scope, git, git_status, git_with},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{collections::HashMap, io::Write, path::PathBuf};

fn patches(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<_> = text.split_inclusive('\n').collect();
    let starts: Vec<_> = lines
        .iter()
        .enumerate()
        .filter(|(_, s)| s.starts_with("@@ "))
        .map(|(i, _)| i)
        .collect();
    let header = lines[..starts.first().copied().unwrap_or(0)].concat();
    starts
        .iter()
        .enumerate()
        .map(|(i, start)| {
            (
                *start,
                format!(
                    "{header}{}",
                    lines[*start..starts.get(i + 1).copied().unwrap_or(lines.len())].concat()
                ),
            )
        })
        .collect()
}
pub fn hunks(text: &str, digest: &str, untracked: bool) -> Value {
    if untracked
        || text.contains("GIT binary patch")
        || text.contains("Binary files ")
        || text.lines().any(|l| l.starts_with("old mode "))
        || text.lines().any(|l| l.starts_with("new mode "))
    {
        return json!([]);
    }
    json!(patches(text).iter().enumerate().map(|(i,(line,patch))|json!({"id":sha(format!("{digest}:{i}:{patch}").as_bytes()),"line":line})).collect::<Vec<_>>())
}
struct IndexGuard {
    lock: PathBuf,
    temporary: PathBuf,
    owns_lock: bool,
}
impl Drop for IndexGuard {
    fn drop(&mut self) {
        if self.owns_lock {
            let _ = std::fs::remove_file(&self.lock);
        }
        let _ = std::fs::remove_file(&self.temporary);
        let _ = std::fs::remove_file(self.temporary.with_extension("lock"));
    }
}
pub async fn stage_hunk(app: &Workbench, scope: &Scope, body: &Value) -> Result<Value> {
    let raw = body["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少文件路径"))?;
    let staged = body["staged"] == true;
    let index = String::from_utf8(
        git(
            &scope.root,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        )
        .await?,
    )?;
    let index = PathBuf::from(index.trim());
    let lock_path = PathBuf::from(format!("{}.lock", index.display()));
    let mut lock = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
        .map_err(|_| anyhow::anyhow!("Git 索引正在被其他操作使用，请稍后刷新重试"))?;
    let mut guard = IndexGuard {
        lock: lock_path,
        owns_lock: true,
        temporary: index.with_file_name(format!("workbench-index-{}", uuid::Uuid::new_v4())),
    };
    let result = async {
        let preview = crate::workspace::diff(app, scope, raw, staged).await?;
        ensure!(
            body["digest"].is_string() && preview["digest"] == body["digest"],
            "Git 差异已变化，请刷新后重试"
        );
        ensure!(preview["conflict"] != true, "请先处理文件合并冲突");
        let hs = preview["hunks"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("逐块操作不可用"))?;
        let position = hs
            .iter()
            .position(|h| h["id"] == body["hunk_id"] && body["hunk_id"].is_string())
            .ok_or_else(|| anyhow::anyhow!("差异块无效，请刷新后重试"))?;
        let text = preview["diff"].as_str().unwrap_or("");
        let patch = patches(text)[position].1.clone();
        if index.exists() {
            std::fs::copy(&index, &guard.temporary)?;
        } else {
            git_with(
                &scope.root,
                &["read-tree", "--empty"],
                Some(&guard.temporary),
                None,
            )
            .await?;
        }
        let mut args = vec!["apply", "--cached", "--whitespace=nowarn"];
        if staged {
            args.push("--reverse");
        }
        args.push("--check");
        git_with(
            &scope.root,
            &args,
            Some(&guard.temporary),
            Some(patch.as_bytes()),
        )
        .await?;
        args.pop();
        git_with(
            &scope.root,
            &args,
            Some(&guard.temporary),
            Some(patch.as_bytes()),
        )
        .await?;
        let latest = crate::workspace::diff(app, scope, raw, staged).await?;
        ensure!(
            latest["digest"] == preview["digest"],
            "Git 差异已变化，请刷新后重试"
        );
        lock.write_all(&std::fs::read(&guard.temporary)?)?;
        if let Ok(meta) = std::fs::metadata(&index) {
            lock.set_permissions(meta.permissions())?;
        }
        lock.sync_all()?;
        std::fs::rename(&guard.lock, &index)?;
        guard.owns_lock = false;
        git_status(app, scope).await
    }
    .await;
    drop(guard);
    result
}
async fn oid(scope: &Scope, reference: &str) -> Result<String> {
    ensure!(
        !reference.is_empty()
            && reference.len() <= 200
            && !reference.starts_with('-')
            && !reference.contains(['\n', '\0']),
        "Git 引用无效"
    );
    Ok(String::from_utf8(
        git(
            &scope.root,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{reference}^{{commit}}"),
            ],
        )
        .await?,
    )?
    .trim()
    .into())
}
pub async fn refs(app: &Workbench, scope: &Scope) -> Result<Value> {
    git_status(app, scope).await?;
    let branches = String::from_utf8(
        git(
            &scope.root,
            &[
                "for-each-ref",
                "--count=200",
                "--format=%(refname)",
                "refs/heads",
                "refs/remotes",
            ],
        )
        .await?,
    )?;
    let commits = git(&scope.root, &["log", "-50", "--format=%H%x00%s"])
        .await
        .unwrap_or_default();
    let commits = String::from_utf8_lossy(&commits)
        .lines()
        .filter_map(|l| {
            l.split_once('\0')
                .map(|(id, title)| json!({"id":id,"title":title}))
        })
        .collect::<Vec<_>>();
    Ok(json!({"branches":branches.lines().collect::<Vec<_>>(),"commits":commits}))
}
fn owned(app: &Workbench, scope: &Scope, id: &str) -> Result<Value> {
    let source = app
        .store
        .entity("git_review_source", id)?
        .ok_or_else(|| anyhow::anyhow!("评审来源不存在"))?;
    ensure!(
        source["project"] == scope.project
            && source["thread_id"] == scope.thread
            && source["root"].as_str() == scope.root.to_str(),
        "评审来源不属于当前会话目录"
    );
    Ok(source)
}
async fn local_snapshot(app: &Workbench, scope: &Scope, mut source: Value) -> Result<Value> {
    let kind = source["kind"].as_str().unwrap_or("");
    let head = oid(scope, source["head_ref"].as_str().unwrap_or("HEAD")).await?;
    let base = if kind == "branch" {
        let base = oid(scope, source["base_ref"].as_str().unwrap_or("")).await?;
        String::from_utf8(git(&scope.root, &["merge-base", &base, &head]).await?)?
            .trim()
            .to_string()
    } else {
        let parents = String::from_utf8(
            git(&scope.root, &["rev-list", "--parents", "-n", "1", &head]).await?,
        )?;
        if let Some(parent) = parents.split_whitespace().nth(1) {
            parent.into()
        } else {
            String::from_utf8(
                git_with(
                    &scope.root,
                    &["hash-object", "-t", "tree", "--stdin"],
                    None,
                    Some(b""),
                )
                .await?,
            )?
            .trim()
            .into()
        }
    };
    let names = git(
        &scope.root,
        &[
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            &base,
            &head,
            "--",
        ],
    )
    .await?;
    let mut files = Vec::new();
    let mut hidden = 0;
    for raw in names.split(|v| *v == 0).filter(|v| !v.is_empty()) {
        if let Ok(path) = std::str::from_utf8(raw)
            && scope.path(app, path).is_ok()
        {
            files.push(json!({"path":path}));
        } else {
            hidden += 1;
        }
    }
    source["base_sha"] = json!(base);
    source["head_sha"] = json!(head);
    source["files"] = json!(files);
    source["hidden"] = json!(hidden);
    Ok(source)
}
pub async fn preview(app: &Workbench, scope: &Scope, id: &str, path: &str) -> Result<Value> {
    scope.path(app, path)?;
    let stored = owned(app, scope, id)?;
    let mut source = if stored["kind"] == "pr" {
        stored
    } else {
        local_snapshot(app, scope, stored).await?
    };
    let file = source["files"]
        .as_array()
        .and_then(|fs| fs.iter().find(|f| f["path"] == path))
        .ok_or_else(|| anyhow::anyhow!("文件不在当前差异中"))?;
    let text = if source["kind"] == "pr" {
        file["diff"].as_str().unwrap_or("").to_string()
    } else {
        String::from_utf8_lossy(
            &git(
                &scope.root,
                &[
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-renames",
                    source["base_sha"].as_str().unwrap_or(""),
                    source["head_sha"].as_str().unwrap_or(""),
                    "--",
                    path,
                ],
            )
            .await?,
        )
        .into_owned()
    };
    let digest = sha(format!(
        "{}:{}:{path}:{text}",
        source["base_sha"], source["head_sha"]
    )
    .as_bytes());
    let comments = app
        .store
        .entities("review_comment")?
        .into_iter()
        .filter(|v| {
            v["source_id"] == id
                && v["path"] == path
                && v["project"] == scope.project
                && v["root"] == source["root"]
        })
        .map(|mut c| {
            c["stale"] = json!(c["digest"] != digest);
            c
        })
        .collect::<Vec<_>>();
    let limited = file["limited"] == true;
    source["files"] = json!(
        source["files"]
            .as_array()
            .map(|a| a
                .iter()
                .map(|f| json!({"path":f["path"],"limited":f["limited"]}))
                .collect::<Vec<_>>())
            .unwrap_or_default()
    );
    Ok(
        json!({"source_id":id,"source":source,"root":scope.root,"path":path,"diff":text,"digest":digest,"comments":comments,"hunks":[],"conflict":false,"staged":false,"limited":limited}),
    )
}

// Only GitHub.com GET endpoints; no redirects or credentials sent to user-controlled hosts.
async fn github(
    client: &reqwest::Client,
    endpoint: &str,
    token: Option<&str>,
    path: &str,
) -> Result<Value> {
    let mut req = client
        .get(format!("{endpoint}{path}"))
        .header("User-Agent", "NEXUS-Workbench")
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2026-03-10");
    if let Some(token) = token {
        req = req.bearer_auth(token);
    }
    let mut response = req
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("GitHub 连接失败，请检查网络"))?;
    ensure!(
        response.status().is_success(),
        "GitHub 读取失败（{}）；私有仓库需要 GH_TOKEN 或 GITHUB_TOKEN 的只读权限",
        response.status().as_u16()
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 2_000_000,
            "PR 响应超过 2 MB，请缩小范围"
        );
        bytes.extend(chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}
pub fn pr_identity(raw: &str) -> Result<(String, String, u64)> {
    let url = url::Url::parse(raw)?;
    ensure!(
        url.scheme() == "https"
            && url.host_str() == Some("github.com")
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "请输入 https://github.com/owner/repo/pull/编号"
    );
    let parts = url
        .path()
        .trim_end_matches('/')
        .trim_start_matches('/')
        .split('/')
        .collect::<Vec<_>>();
    ensure!(
        parts.len() == 4
            && parts[2] == "pull"
            && parts[..2].iter().all(|s| !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))),
        "PR 地址格式无效"
    );
    let number = parts[3].parse::<u64>()?;
    ensure!(number > 0, "PR 编号无效");
    Ok((parts[0].into(), parts[1].into(), number))
}
async fn pull_request(app: &Workbench, scope: &Scope, url: &str) -> Result<Value> {
    let token = std::env::var("GH_TOKEN")
        .or_else(|_| std::env::var("GITHUB_TOKEN"))
        .ok();
    pull_request_from(app, scope, url, "https://api.github.com", token.as_deref()).await
}
async fn pull_request_from(
    app: &Workbench,
    scope: &Scope,
    url: &str,
    endpoint: &str,
    token: Option<&str>,
) -> Result<Value> {
    let (owner, repo, number) = pr_identity(url)?;
    let path = format!("/repos/{owner}/{repo}/pulls/{number}");
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(12))
        .build()?;
    let pr = github(&client, endpoint, token, &path).await?;
    let count = pr["changed_files"].as_u64().unwrap_or(u64::MAX);
    ensure!(
        count <= 1000,
        "PR 超过 1000 个文件，请使用 GitHub 查看完整差异"
    );
    let mut files = Vec::new();
    let mut hidden = 0;
    for page in 1..=10 {
        let batch = github(
            &client,
            endpoint,
            token,
            &format!("{path}/files?per_page=100&page={page}"),
        )
        .await?;
        let batch = batch
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("PR 文件响应无效"))?;
        for f in batch {
            let raw = f["filename"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("PR 文件路径无效"))?;
            if scope.path(app, raw).is_err() {
                hidden += 1;
                continue;
            }
            let old = f["previous_filename"].as_str().unwrap_or(raw);
            if scope.path(app, old).is_err() {
                hidden += 1;
                continue;
            }
            let patch = f["patch"].as_str().unwrap_or("");
            files.push(json!({"path":raw,"previous_path":old,"status":f["status"],"diff":format!("--- a/{old}\n+++ b/{raw}\n{patch}\n"),"limited":patch.is_empty() || patch.lines().filter(|l|l.starts_with('+')).count() as u64 != f["additions"].as_u64().unwrap_or(u64::MAX) || patch.lines().filter(|l|l.starts_with('-')).count() as u64 != f["deletions"].as_u64().unwrap_or(u64::MAX)}));
        }
        if batch.len() < 100 {
            break;
        }
    }
    ensure!(
        files.len() + hidden == count as usize,
        "PR 文件列表不完整，请刷新重试"
    );
    let next = github(&client, endpoint, token, &path).await?;
    ensure!(
        pr["head"]["sha"] == next["head"]["sha"]
            && pr["base"]["sha"] == next["base"]["sha"]
            && pr["updated_at"] == next["updated_at"],
        "PR 在读取期间已更新，请重试"
    );
    let id = sha(format!(
        "{}:{}:{}:{url}",
        scope.project,
        scope.thread,
        scope.root.display()
    )
    .as_bytes());
    let value = json!({"id":id,"kind":"pr","project":scope.project,"thread_id":scope.thread,"root":scope.root,"url":url,"title":pr["title"],"body":pr["body"],"state":pr["state"],"draft":pr["draft"],"base_sha":pr["base"]["sha"],"head_sha":pr["head"]["sha"],"base_ref":pr["base"]["ref"],"head_ref":pr["head"]["ref"],"fetched_at":now(),"files":files,"hidden":hidden});
    ensure!(
        value.to_string().len() <= 6_000_000,
        "PR 快照超过 6 MB，请使用 GitHub 查看"
    );
    app.store.put("git_review_source", &id, value.clone())?;
    Ok(value)
}
pub async fn handle(
    app: &Workbench,
    scope: &Scope,
    method: &str,
    parts: &[&str],
    query: &HashMap<String, String>,
    body: &Value,
) -> Result<Value> {
    match (method, parts) {
        ("GET", []) => Ok(json!(
            app.store
                .entities("git_review_source")?
                .into_iter()
                .filter(|v| v["project"] == scope.project
                    && v["thread_id"] == scope.thread
                    && v["root"].as_str() == scope.root.to_str())
                .map(|mut v| {
                    v.as_object_mut().map(|o| o.remove("files"));
                    v
                })
                .collect::<Vec<_>>()
        )),
        ("POST", []) => {
            ensure!(
                body["root"].as_str() == scope.root.to_str(),
                "工作目录已变化，请刷新"
            );
            if body["kind"] == "pr" {
                return tokio::time::timeout(
                    std::time::Duration::from_secs(45),
                    pull_request(app, scope, body["url"].as_str().unwrap_or("")),
                )
                .await
                .map_err(|_| anyhow::anyhow!("PR 读取超时，旧快照仍保留，请重试"))?;
            }
            ensure!(
                matches!(body["kind"].as_str(), Some("branch" | "commit")),
                "评审来源类型无效"
            );
            let id = crate::types::id("review");
            let head = body["head_ref"].as_str().unwrap_or("HEAD");
            let source = json!({"id":id,"project":scope.project,"thread_id":scope.thread,"root":scope.root,"kind":body["kind"],"base_ref":body["base_ref"],"head_ref":if body["kind"]=="commit" {oid(scope,head).await?}else{head.to_string()},"title":if body["kind"]=="commit" {format!("提交 {head}")}else{format!("{} → {head}",body["base_ref"].as_str().unwrap_or(""))}});
            let snapshot = local_snapshot(app, scope, source).await?;
            app.store.put("git_review_source", &id, snapshot.clone())?;
            Ok(snapshot)
        }
        ("GET", [id]) => {
            let value = owned(app, scope, id)?;
            if value["kind"] == "pr" {
                Ok(value)
            } else {
                local_snapshot(app, scope, value).await
            }
        }
        ("GET", [id, "diff"]) => {
            preview(
                app,
                scope,
                id,
                query.get("path").map(String::as_str).unwrap_or(""),
            )
            .await
        }
        ("DELETE", [id]) => {
            owned(app, scope, id)?;
            app.store.delete("git_review_source", id)?;
            Ok(json!({"deleted":true}))
        }
        _ => anyhow::bail!("评审来源接口不存在"),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use axum::{
        Json, Router,
        extract::{Request, State},
        routing::get,
    };
    use std::{
        future::IntoFuture,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };
    struct Fixture {
        reads: AtomicUsize,
        moved: bool,
    }
    async fn pr(State(state): State<Arc<Fixture>>, request: Request) -> Json<Value> {
        assert_eq!(request.headers()["authorization"], "Bearer fixture-only");
        let index = state.reads.fetch_add(1, Ordering::SeqCst);
        Json(
            json!({"title":"Fixture PR","body":"Review evidence","state":"open","changed_files":3,"updated_at":"now","base":{"sha":"base","ref":"main"},"head":{"sha":if state.moved&&index>0{"changed"}else{"head"},"ref":"feature"}}),
        )
    }
    async fn files() -> Json<Value> {
        Json(json!([
            {"filename":"file.txt","status":"modified","patch":"@@ -1 +1 @@\n-before\n+after","additions":1,"deletions":1},
            {"filename":"binary.dat","status":"modified","additions":0,"deletions":0},
            {"filename":".env","status":"modified","patch":"@@ -1 +1 @@\n-secret\n+secret","additions":1,"deletions":1}
        ]))
    }
    #[test]
    fn pr_urls_reject_credentials_hosts_and_path_injection() {
        assert_eq!(
            pr_identity("https://github.com/example/repo/pull/12")
                .unwrap()
                .2,
            12
        );
        for url in [
            "http://github.com/a/b/pull/1",
            "https://evil.test/a/b/pull/1",
            "https://user:secret@github.com/a/b/pull/1",
            "https://github.com/a/b/pull/1?x=y",
            "https://github.com/a/b/pull/0",
            "https://github.com/a/%2fb/pull/2",
        ] {
            assert!(pr_identity(url).is_err(), "{url}");
        }
    }
    async fn fixture(
        moved: bool,
    ) -> Result<(
        tempfile::TempDir,
        Arc<Workbench>,
        Scope,
        String,
        tokio::task::JoinHandle<std::io::Result<()>>,
    )> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("repo");
        std::fs::create_dir(&root)?;
        let app = Workbench::open(temp.path().join("data"), root)?;
        let scope = Scope::resolve(&app, "default", "")?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}", listener.local_addr()?);
        let server = tokio::spawn(
            axum::serve(
                listener,
                Router::new()
                    .route("/repos/example/repo/pulls/12", get(pr))
                    .route("/repos/example/repo/pulls/12/files", get(files))
                    .with_state(Arc::new(Fixture {
                        reads: AtomicUsize::new(0),
                        moved,
                    })),
            )
            .into_future(),
        );
        Ok((temp, app, scope, endpoint, server))
    }
    #[tokio::test]
    async fn github_snapshot_is_read_only_persistent_scoped_and_marks_missing_patches() -> Result<()>
    {
        let (_temp, app, scope, endpoint, server) = fixture(false).await?;
        let source = pull_request_from(
            &app,
            &scope,
            "https://github.com/example/repo/pull/12",
            &endpoint,
            Some("fixture-only"),
        )
        .await?;
        assert_eq!(source["files"].as_array().unwrap().len(), 2);
        assert_eq!(source["hidden"], 1);
        assert_eq!(source["files"][1]["limited"], true);
        let id = source["id"].as_str().unwrap();
        let diff = preview(&app, &scope, id, "file.txt").await?;
        assert!(diff["diff"].as_str().unwrap().contains("+after"));
        assert_eq!(diff["limited"], false);
        assert_eq!(diff["source"]["head_sha"], "head");
        assert!(diff["source"]["files"][0]["diff"].is_null());
        assert!(preview(&app, &scope, id, ".env").await.is_err());
        assert_eq!(
            app.store.entity("git_review_source", id)?.unwrap()["url"],
            source["url"]
        );
        server.abort();
        assert_eq!(
            preview(&app, &scope, id, "file.txt").await?["digest"],
            diff["digest"]
        );
        Ok(())
    }
    #[tokio::test]
    async fn github_moving_snapshot_never_overwrites_saved_review() -> Result<()> {
        let (_temp, app, scope, endpoint, server) = fixture(true).await?;
        assert!(
            pull_request_from(
                &app,
                &scope,
                "https://github.com/example/repo/pull/12",
                &endpoint,
                Some("fixture-only")
            )
            .await
            .is_err()
        );
        assert!(app.store.entities("git_review_source")?.is_empty());
        server.abort();
        Ok(())
    }
}
