//! Explicit, revisioned user operations against one project-scoped Git host.
use crate::{
    Workbench,
    config::atomic_write,
    types::{now, sha, valid_id},
    workspace::Scope,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

const RESPONSE_LIMIT: usize = 2_000_000;
const LOG_LIMIT: usize = 256_000;
#[derive(Clone, Serialize, Deserialize)]
struct Profile {
    provider: String,
    api_base: String,
    repository: String,
    #[serde(default)]
    token: String,
}
impl Default for Profile {
    fn default() -> Self {
        Self {
            provider: "github".into(),
            api_base: "https://api.github.com".into(),
            repository: String::new(),
            token: String::new(),
        }
    }
}
fn profile_path(app: &Workbench, scope: &Scope) -> PathBuf {
    app.data
        .join(format!("forge-{}.json", sha(scope.project.as_bytes())))
}
fn load(app: &Workbench, scope: &Scope) -> Result<(Profile, Value)> {
    let path = profile_path(app, scope);
    if path.exists() {
        ensure!(
            !std::fs::symlink_metadata(&path)?.is_symlink(),
            "平台设置不能重定向"
        );
        let bytes = std::fs::read(path)?;
        ensure!(bytes.len() <= 16000, "平台设置过大");
        Ok((serde_json::from_slice(&bytes)?, json!(sha(&bytes))))
    } else {
        Ok((Profile::default(), Value::Null))
    }
}
fn public(profile: &Profile, revision: Value, scope: &Scope) -> Value {
    json!({"root":scope.root,"provider":profile.provider,"api_base":profile.api_base,"repository":profile.repository,"has_token":!profile.token.is_empty(),"revision":revision})
}
fn endpoint(profile: &Profile) -> Result<url::Url> {
    let url = url::Url::parse(&profile.api_base)?;
    let loopback = url
        .host_str()
        .is_some_and(|host| matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1"));
    ensure!(
        (url.scheme() == "https" || url.scheme() == "http" && loopback)
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "平台API须为HTTPS地址，本机测试可用loopback HTTP；不能包含凭据或查询"
    );
    ensure!(
        matches!(profile.provider.as_str(), "github" | "gitlab"),
        "平台类型无效"
    );
    let segments: Vec<_> = profile.repository.split('/').collect();
    ensure!(
        (2..=12).contains(&segments.len())
            && (profile.provider != "github" || segments.len() == 2)
            && segments.iter().all(|part| !part.is_empty()
                && *part != "."
                && *part != ".."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))),
        "仓库须为owner/repository或GitLab分组路径"
    );
    Ok(url)
}
fn token(profile: &Profile) -> Option<String> {
    if !profile.token.is_empty() {
        return Some(profile.token.clone());
    }
    let url = url::Url::parse(&profile.api_base).ok()?;
    if profile.provider == "github"
        && url.scheme() == "https"
        && url.host_str() == Some("api.github.com")
        && url.port().is_none()
        && matches!(url.path(), "" | "/")
    {
        std::env::var("GH_TOKEN")
            .or_else(|_| std::env::var("GITHUB_TOKEN"))
            .ok()
    } else {
        None
    }
}
fn encoded(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}
fn repo_path(profile: &Profile) -> String {
    if profile.provider == "github" {
        format!("/repos/{}", profile.repository)
    } else {
        format!("/projects/{}", encoded(&profile.repository))
    }
}
fn pr_path(profile: &Profile, number: u64) -> String {
    format!(
        "{}/{}/{}",
        repo_path(profile),
        if profile.provider == "github" {
            "pulls"
        } else {
            "merge_requests"
        },
        number
    )
}
fn positive(raw: &str) -> Result<u64> {
    let number = raw.parse::<u64>()?;
    ensure!(number > 0, "平台编号无效");
    Ok(number)
}
fn head(value: &Value, profile: &Profile) -> Result<String> {
    let value = if profile.provider == "github" {
        value["head"]["sha"].as_str()
    } else {
        value["diff_refs"]["head_sha"]
            .as_str()
            .or_else(|| value["sha"].as_str())
    }
    .ok_or_else(|| anyhow::anyhow!("平台未提供提交身份"))?;
    ensure!(
        value.len() >= 40 && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_hexdigit()),
        "平台提交身份无效"
    );
    Ok(value.into())
}
async fn response(
    profile: &Profile,
    method: reqwest::Method,
    path: &str,
    body: Option<&Value>,
) -> Result<reqwest::Response> {
    endpoint(profile)?;
    ensure!(
        path.starts_with('/') && !path.starts_with("//"),
        "平台路由无效"
    );
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let mut request = client
        .request(
            method,
            format!("{}{}", profile.api_base.trim_end_matches('/'), path),
        )
        .header("User-Agent", "NEXUS-Workbench")
        .header("Accept", "application/json");
    if profile.provider == "github" {
        request = request.header("X-GitHub-Api-Version", "2026-03-10");
    }
    if let Some(token) = token(profile) {
        request = if profile.provider == "gitlab" {
            request.header("PRIVATE-TOKEN", token)
        } else {
            request.bearer_auth(token)
        }
    }
    if let Some(body) = body {
        request = request.json(body)
    }
    request
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("平台请求未确认，请核对连接或操作回执"))
}
async fn read_bytes(
    mut response: reqwest::Response,
    limit: usize,
    truncatable: bool,
) -> Result<(Vec<u8>, bool)> {
    ensure!(
        response.status().is_success(),
        "平台返回HTTP {}，未跟随重定向",
        response.status().as_u16()
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!("平台响应接收中断"))?
    {
        if bytes.len() + chunk.len() > limit {
            ensure!(truncatable, "平台响应超过大小限制");
            let remain = limit - bytes.len();
            bytes.extend_from_slice(&chunk[..remain]);
            return Ok((bytes, true));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((bytes, false))
}
async fn get(profile: &Profile, path: &str) -> Result<Value> {
    let (bytes, _) = read_bytes(
        response(profile, reqwest::Method::GET, path, None).await?,
        RESPONSE_LIMIT,
        false,
    )
    .await?;
    serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("平台JSON响应无效"))
}
async fn check_pr(profile: &Profile, number: u64, expected: &str) -> Result<Value> {
    let pr = get(profile, &pr_path(profile, number)).await?;
    ensure!(
        (if profile.provider == "github" {
            pr["number"].as_u64()
        } else {
            pr["iid"].as_u64()
        }) == Some(number),
        "平台返回其他PR/MR身份"
    );
    ensure!(
        head(&pr, profile)? == expected,
        "PR/MR提交已变化，请刷新并重新预览"
    );
    Ok(pr)
}
fn summary(pr: &Value, profile: &Profile) -> Result<Value> {
    Ok(
        json!({"number":if profile.provider=="github"{&pr["number"]}else{&pr["iid"]},"id":pr["id"],"title":pr["title"],"url":if profile.provider=="github"{&pr["html_url"]}else{&pr["web_url"]},"state":pr["state"],"head_sha":head(pr,profile)?}),
    )
}
async fn snapshot(app: &Workbench, scope: &Scope, profile: &Profile, number: u64) -> Result<Value> {
    let pr = get(profile, &pr_path(profile, number)).await?;
    let expected = head(&pr, profile)?;
    let mut files = Vec::new();
    let mut hidden = 0;
    let mut total = 0;
    let mut finished = false;
    for page in 1..=10 {
        let suffix = if profile.provider == "github" {
            "files"
        } else {
            "diffs"
        };
        let batch = get(
            profile,
            &format!(
                "{}/{suffix}?per_page=100&page={page}",
                pr_path(profile, number)
            ),
        )
        .await?;
        let batch = batch
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("平台差异响应无效"))?;
        for item in batch {
            total += 1;
            let new = if profile.provider == "github" {
                item["filename"].as_str()
            } else {
                item["new_path"].as_str()
            }
            .ok_or_else(|| anyhow::anyhow!("平台文件路径无效"))?;
            let old = if profile.provider == "github" {
                item["previous_filename"].as_str().unwrap_or(new)
            } else {
                item["old_path"].as_str().unwrap_or(new)
            };
            if scope.path(app, new).is_err() || scope.path(app, old).is_err() {
                hidden += 1;
                continue;
            }
            let patch = if profile.provider == "github" {
                item["patch"].as_str()
            } else {
                item["diff"].as_str()
            }
            .unwrap_or("");
            let limited = patch.is_empty()
                || item["too_large"] == true
                || item["collapsed"] == true
                || profile.provider == "github"
                    && (patch.lines().filter(|line| line.starts_with('+')).count() as u64
                        != item["additions"].as_u64().unwrap_or(u64::MAX)
                        || patch.lines().filter(|line| line.starts_with('-')).count() as u64
                            != item["deletions"].as_u64().unwrap_or(u64::MAX));
            files.push(json!({"path":new,"previous_path":old,"diff":format!("--- a/{old}\n+++ b/{new}\n{patch}\n"),"status":item["status"],"limited":limited}));
        }
        if batch.len() < 100 {
            finished = true;
            break;
        }
    }
    ensure!(finished, "平台差异达到1000项边界，请缩小评审范围");
    if profile.provider == "github" {
        ensure!(
            pr["changed_files"].as_u64() == Some(total),
            "PR差异列表不完整"
        )
    }
    let checked = check_pr(profile, number, &expected).await?;
    ensure!(
        pr["base"] == checked["base"]
            && pr["diff_refs"] == checked["diff_refs"]
            && pr["updated_at"] == checked["updated_at"],
        "PR/MR在读取差异期间已变化"
    );
    let url = if profile.provider == "github" {
        &pr["html_url"]
    } else {
        &pr["web_url"]
    };
    let id = sha(format!(
        "{}:{}:{}:{}:{}",
        scope.project,
        scope.thread,
        scope.root.display(),
        profile.api_base,
        url
    )
    .as_bytes());
    let value = json!({"id":id,"kind":"pr","provider":profile.provider,"api_base":profile.api_base,"repository":profile.repository,"project":scope.project,"thread_id":scope.thread,"root":scope.root,"url":url,"number":number,"title":pr["title"],"body":if profile.provider=="github"{&pr["body"]}else{&pr["description"]},"state":pr["state"],"base_sha":if profile.provider=="github"{&pr["base"]["sha"]}else{&pr["diff_refs"]["base_sha"]},"head_sha":expected,"base_ref":if profile.provider=="github"{&pr["base"]["ref"]}else{&pr["target_branch"]},"head_ref":if profile.provider=="github"{&pr["head"]["ref"]}else{&pr["source_branch"]},"fetched_at":now(),"files":files,"hidden":hidden});
    ensure!(value.to_string().len() <= 6_000_000, "评审快照超过6MB");
    app.store.put("git_review_source", &id, value.clone())?;
    Ok(value)
}
async fn local_comments(
    app: &Workbench,
    scope: &Scope,
    profile: &Profile,
    request: &Value,
    expected: &str,
) -> Result<Vec<Value>> {
    let ids = request["comment_ids"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    ensure!(ids.len() <= 50, "一次最多发布50条意见");
    let mut seen = HashSet::new();
    let mut comments = Vec::new();
    for id in ids {
        let id = id
            .as_str()
            .filter(|id| valid_id(id) && seen.insert(id.to_string()))
            .ok_or_else(|| anyhow::anyhow!("意见标识无效或重复"))?;
        let comment = app
            .store
            .entity("review_comment", id)?
            .ok_or_else(|| anyhow::anyhow!("意见不存在"))?;
        let source_id = comment["source_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("请选择关联当前PR/MR快照的本地意见"))?;
        let source = app
            .store
            .entity("git_review_source", source_id)?
            .ok_or_else(|| anyhow::anyhow!("评审来源已解除"))?;
        let (number, same_host) = if source["api_base"].is_string() {
            (
                source["number"].as_u64(),
                source["api_base"] == profile.api_base
                    && source["repository"] == profile.repository
                    && source["provider"] == profile.provider,
            )
        } else if profile.provider == "github" && profile.api_base == "https://api.github.com" {
            match crate::git_review::pr_identity(source["url"].as_str().unwrap_or("")) {
                Ok((owner, repo, number)) => (
                    Some(number),
                    format!("{owner}/{repo}") == profile.repository,
                ),
                Err(_) => (None, false),
            }
        } else {
            (None, false)
        };
        ensure!(
            source["project"] == scope.project
                && source["thread_id"] == scope.thread
                && source["root"].as_str() == scope.root.to_str()
                && source["head_sha"] == expected
                && number == request["number"].as_u64()
                && same_host,
            "意见不属于当前PR/MR与提交"
        );
        let preview = crate::git_review::preview(
            app,
            scope,
            source_id,
            comment["path"].as_str().unwrap_or(""),
        )
        .await?;
        ensure!(
            preview["limited"] != true && preview["digest"] == comment["digest"],
            "意见差异已变化或补丁不完整"
        );
        comments.push(comment)
    }
    Ok(comments)
}
async fn preview(
    app: &Workbench,
    scope: &Scope,
    profile: &Profile,
    revision: &Value,
    request: &Value,
) -> Result<Value> {
    scope.writable(app, request)?;
    endpoint(profile)?;
    let expected = request["expected_head"]
        .as_str()
        .filter(|sha| {
            sha.len() >= 40 && sha.len() <= 64 && sha.bytes().all(|b| b.is_ascii_hexdigit())
        })
        .ok_or_else(|| anyhow::anyhow!("请提供已核对的提交SHA"))?;
    let body = request["body"].as_str().unwrap_or("");
    ensure!(body.len() <= 60000, "PR正文/评审超过60KB");
    let (route, wire) = match request["action"].as_str() {
        Some("create_pr") => {
            let local = String::from_utf8(
                crate::worktrees::git(&scope.root, &["rev-parse", "HEAD"], None).await?,
            )?;
            ensure!(local.trim() == expected, "本地提交已变化，请刷新");
            let branch = request["head"]
                .as_str()
                .filter(|v| {
                    !v.is_empty()
                        && v.len() <= 200
                        && !v.starts_with('-')
                        && !v.chars().any(char::is_control)
                })
                .ok_or_else(|| anyhow::anyhow!("来源分支无效"))?;
            let base = request["base"]
                .as_str()
                .filter(|v| {
                    !v.is_empty()
                        && v.len() <= 200
                        && !v.starts_with('-')
                        && !v.chars().any(char::is_control)
                })
                .ok_or_else(|| anyhow::anyhow!("目标分支无效"))?;
            crate::worktrees::git(&scope.root, &["check-ref-format", "--branch", branch], None)
                .await?;
            crate::worktrees::git(&scope.root, &["check-ref-format", "--branch", base], None)
                .await?;
            let remote = get(
                profile,
                &format!(
                    "{}/{}/{}",
                    repo_path(profile),
                    if profile.provider == "github" {
                        "branches"
                    } else {
                        "repository/branches"
                    },
                    encoded(branch)
                ),
            )
            .await?;
            let remote_head = if profile.provider == "github" {
                remote["commit"]["sha"].as_str()
            } else {
                remote["commit"]["id"].as_str()
            };
            ensure!(
                remote_head == Some(expected),
                "来源分支尚未推送到已核对提交"
            );
            let title = request["title"]
                .as_str()
                .filter(|v| !v.trim().is_empty() && v.len() <= 500 && !v.contains('\n'))
                .ok_or_else(|| anyhow::anyhow!("PR/MR标题无效"))?;
            if profile.provider == "github" {
                (
                    format!("{}/pulls", repo_path(profile)),
                    json!({"title":title,"body":body,"head":branch,"base":base,"draft":request["draft"]==true}),
                )
            } else {
                (
                    format!("{}/merge_requests", repo_path(profile)),
                    json!({"title":if request["draft"]==true&&!title.starts_with("Draft:"){format!("Draft: {title}")}else{title.to_string()},"description":body,"source_branch":branch,"target_branch":base}),
                )
            }
        }
        Some("publish_review") => {
            let number = request["number"]
                .as_u64()
                .filter(|v| *v > 0)
                .ok_or_else(|| anyhow::anyhow!("PR/MR编号无效"))?;
            check_pr(profile, number, expected).await?;
            let comments = local_comments(app, scope, profile, request, expected).await?;
            ensure!(
                !body.trim().is_empty() || !comments.is_empty(),
                "请填写评审或选择本地意见"
            );
            let mut aggregate = body.to_string();
            for comment in comments {
                aggregate.push_str(&format!(
                    "\n\n- {}:{} ({}): {}",
                    comment["path"].as_str().unwrap_or(""),
                    comment["line"],
                    comment["side"].as_str().unwrap_or(""),
                    comment["text"].as_str().unwrap_or("")
                ))
            }
            ensure!(aggregate.len() <= 60000, "汇总评审超过60KB");
            if profile.provider == "github" {
                (
                    format!("{}/reviews", pr_path(profile, number)),
                    json!({"body":aggregate,"event":"COMMENT","commit_id":expected}),
                )
            } else {
                (
                    format!("{}/notes", pr_path(profile, number)),
                    json!({"body":format!("{aggregate}\n\n提交：`{expected}`")}),
                )
            }
        }
        _ => anyhow::bail!("平台写入操作无效"),
    };
    let digest=sha(json!({"project":scope.project,"thread":scope.thread,"root":scope.root,"revision":revision,"request":request,"route":route,"wire":wire}).to_string().as_bytes());
    Ok(
        json!({"root":scope.root,"digest":digest,"request":request,"route":route,"wire":wire,"provider":profile.provider,"repository":profile.repository,"expected_head":expected,"review_mode":"summary"}),
    )
}
pub async fn handle(
    app: &Workbench,
    scope: &Scope,
    method: &str,
    parts: &[&str],
    query: &HashMap<String, String>,
    body: &Value,
) -> Result<Value> {
    let (profile, revision) = load(app, scope)?;
    match (method, parts) {
        ("GET", ["config"]) => Ok(public(&profile, revision, scope)),
        ("PUT", ["config"]) => {
            scope.writable(app, body)?;
            ensure!(body["revision"] == revision, "平台设置版本冲突");
            let mut next: Profile = serde_json::from_value(
                json!({"provider":body["provider"],"api_base":body["api_base"],"repository":body["repository"],"token":body["token"].as_str().unwrap_or("")}),
            )?;
            next.api_base = next.api_base.trim().trim_end_matches('/').into();
            endpoint(&next)?;
            ensure!(
                next.token.len() <= 4000
                    && !next
                        .token
                        .chars()
                        .any(|c| c.is_whitespace() || c.is_control()),
                "平台密钥无效"
            );
            if next.token.is_empty()
                && body["clear_token"] != true
                && profile.provider == next.provider
                && profile.api_base == next.api_base
                && profile.repository == next.repository
            {
                next.token = profile.token
            }
            atomic_write(
                &profile_path(app, scope),
                &serde_json::to_vec_pretty(&next)?,
                true,
            )?;
            let (next, revision) = load(app, scope)?;
            Ok(public(&next, revision, scope))
        }
        ("GET", ["operations"]) => Ok(
            json!({"operations":app.store.entities("forge_operation")?.into_iter().filter(|v|v["project"]==scope.project&&v["api_base"]==profile.api_base&&v["repository"]==profile.repository).collect::<Vec<_>>()}),
        ),
        ("POST", ["operations", operation_id, "reconcile"]) => {
            scope.writable(app, body)?;
            ensure!(
                body["reviewed"] == true
                    && matches!(body["outcome"].as_str(), Some("applied" | "not_applied")),
                "请先在平台核对实际结果"
            );
            let mut operation = app
                .store
                .entity("forge_operation", operation_id)?
                .ok_or_else(|| anyhow::anyhow!("平台操作不存在"))?;
            ensure!(
                operation["project"] == scope.project
                    && operation["api_base"] == profile.api_base
                    && operation["repository"] == profile.repository,
                "平台操作不属于当前项目和连接"
            );
            ensure!(
                matches!(operation["status"].as_str(), Some("unknown" | "executing")),
                "此操作已经收束"
            );
            operation["status"] = json!("reconciled");
            operation["outcome"] = body["outcome"].clone();
            operation["authority"] = json!("user-confirmed");
            operation["closed_at"] = json!(now());
            app.store
                .put("forge_operation", operation_id, operation.clone())?;
            Ok(operation)
        }
        ("GET", ["comments"]) => {
            let source_id = query
                .get("source_id")
                .ok_or_else(|| anyhow::anyhow!("缺少评审来源"))?;
            let source = app
                .store
                .entity("git_review_source", source_id)?
                .ok_or_else(|| anyhow::anyhow!("评审来源不存在"))?;
            ensure!(
                source["project"] == scope.project
                    && source["thread_id"] == scope.thread
                    && source["root"].as_str() == scope.root.to_str(),
                "评审来源不属于此聊天"
            );
            Ok(
                json!({"head_sha":source["head_sha"],"number":source["number"],"comments":app.store.entities("review_comment")?.into_iter().filter(|comment|comment["project"]==scope.project&&comment["root"].as_str()==scope.root.to_str()&&comment["source_id"]==*source_id).collect::<Vec<_>>()}),
            )
        }
        ("GET", ["prs", number]) => {
            let pr = get(&profile, &pr_path(&profile, positive(number)?)).await?;
            if let Some(expected) = query.get("head") {
                ensure!(head(&pr, &profile)? == *expected, "PR/MR提交已变化")
            }
            summary(&pr, &profile)
        }
        ("POST", ["snapshot"]) => {
            ensure!(
                body["root"].as_str() == scope.root.to_str(),
                "工作目录已变化"
            );
            snapshot(
                app,
                scope,
                &profile,
                body["number"]
                    .as_u64()
                    .filter(|v| *v > 0)
                    .ok_or_else(|| anyhow::anyhow!("PR/MR编号无效"))?,
            )
            .await
        }
        ("GET", ["prs", number, "checks"]) => {
            let number = positive(number)?;
            let expected = query
                .get("head")
                .ok_or_else(|| anyhow::anyhow!("请绑定PR提交SHA"))?;
            check_pr(&profile, number, expected).await?;
            let page = query
                .get("page")
                .map(|s| positive(s))
                .transpose()?
                .unwrap_or(1);
            ensure!(page <= 100, "分页过大");
            if profile.provider == "github" {
                let checks = get(
                    &profile,
                    &format!(
                        "{}/commits/{}/check-runs?per_page=100&page={page}",
                        repo_path(&profile),
                        encoded(expected)
                    ),
                )
                .await?;
                let statuses = get(
                    &profile,
                    &format!(
                        "{}/commits/{}/status?per_page=100&page={page}",
                        repo_path(&profile),
                        encoded(expected)
                    ),
                )
                .await?;
                ensure!(
                    checks["check_runs"].as_array().is_some_and(|items| items
                        .iter()
                        .all(|item| item["head_sha"] == *expected))
                        && statuses["statuses"].is_array(),
                    "CI检查响应或提交身份无效"
                );
                Ok(
                    json!({"head_sha":expected,"checks":checks["check_runs"],"statuses":statuses["statuses"],"truncated":checks["total_count"].as_u64().unwrap_or(0)>100*page||statuses["total_count"].as_u64().unwrap_or(0)>100*page,"page":page}),
                )
            } else {
                let pipelines = get(
                    &profile,
                    &format!(
                        "{}/pipelines?per_page=100&page={page}",
                        pr_path(&profile, number)
                    ),
                )
                .await?;
                let items = pipelines
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("流水线响应无效"))?;
                Ok(
                    json!({"head_sha":expected,"checks":items.iter().filter(|v|v["sha"]==*expected).collect::<Vec<_>>(),"truncated":items.len()==100,"page":page}),
                )
            }
        }
        ("GET", ["checks", id, "annotations"]) => {
            ensure!(profile.provider == "github", "GitLab请读取流水线job日志");
            let expected = query
                .get("head")
                .ok_or_else(|| anyhow::anyhow!("缺少提交SHA"))?;
            let path = format!("{}/check-runs/{}", repo_path(&profile), positive(id)?);
            let check = get(&profile, &path).await?;
            ensure!(check["head_sha"] == *expected, "检查不属于当前提交");
            let values = get(&profile, &format!("{path}/annotations?per_page=100")).await?;
            ensure!(values.is_array(), "检查注释响应无效");
            Ok(
                json!({"head_sha":expected,"annotations":values,"truncated":check["output"]["annotations_count"].as_u64().unwrap_or(0)>100}),
            )
        }
        ("GET", ["runs", id, "jobs"]) => {
            let expected = query
                .get("head")
                .ok_or_else(|| anyhow::anyhow!("缺少提交SHA"))?;
            let path = if profile.provider == "github" {
                format!("{}/actions/runs/{}", repo_path(&profile), positive(id)?)
            } else {
                format!("{}/pipelines/{}", repo_path(&profile), positive(id)?)
            };
            let run = get(&profile, &path).await?;
            ensure!(
                (if profile.provider == "github" {
                    &run["head_sha"]
                } else {
                    &run["sha"]
                }) == expected,
                "流水线不属于当前提交"
            );
            let jobs = get(&profile, &format!("{path}/jobs?per_page=100")).await?;
            let values = if profile.provider == "github" {
                jobs["jobs"].clone()
            } else {
                jobs.clone()
            };
            ensure!(values.is_array(), "流水线任务响应无效");
            Ok(
                json!({"head_sha":expected,"jobs":values,"truncated":values.as_array().is_some_and(|v|v.len()==100)||jobs["total_count"].as_u64().unwrap_or(0)>100}),
            )
        }
        ("GET", ["jobs", id, "logs"]) => {
            let expected = query
                .get("head")
                .ok_or_else(|| anyhow::anyhow!("缺少提交SHA"))?;
            let path = if profile.provider == "github" {
                format!("{}/actions/jobs/{}", repo_path(&profile), positive(id)?)
            } else {
                format!("{}/jobs/{}", repo_path(&profile), positive(id)?)
            };
            let job = get(&profile, &path).await?;
            ensure!(
                (if profile.provider == "github" {
                    &job["head_sha"]
                } else {
                    &job["commit"]["id"]
                }) == expected,
                "Job不属于当前提交"
            );
            let response = response(
                &profile,
                reqwest::Method::GET,
                &format!(
                    "{path}/{}",
                    if profile.provider == "github" {
                        "logs"
                    } else {
                        "trace"
                    }
                ),
                None,
            )
            .await?;
            let response = if response.status().is_redirection() {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| anyhow::anyhow!("日志下载地址缺失"))?;
                let url = url::Url::parse(location)?;
                let host = url.host_str().unwrap_or("");
                ensure!(
                    url.scheme() == "https"
                        && url.username().is_empty()
                        && url.password().is_none()
                        && (host.ends_with(".blob.core.windows.net")
                            || host.ends_with(".githubusercontent.com")),
                    "日志重定向不在支持的存储域名，请在平台查看"
                );
                reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(std::time::Duration::from_secs(30))
                    .build()?
                    .get(url)
                    .send()
                    .await
                    .map_err(|_| anyhow::anyhow!("日志下载中断"))?
            } else {
                response
            };
            let (bytes, truncated) = read_bytes(response, LOG_LIMIT, true).await?;
            Ok(
                json!({"head_sha":expected,"text":String::from_utf8_lossy(&bytes),"truncated":truncated}),
            )
        }
        ("POST", ["preview"]) => preview(app, scope, &profile, &revision, &body["request"]).await,
        ("POST", ["execute"]) => {
            let operation_id = body["operation_id"]
                .as_str()
                .filter(|id| valid_id(id))
                .ok_or_else(|| anyhow::anyhow!("操作标识无效"))?;
            if let Some(prior) = app.store.entity("forge_operation", operation_id)? {
                ensure!(
                    prior["project"] == scope.project
                        && prior["thread"] == scope.thread
                        && prior["root"].as_str() == scope.root.to_str()
                        && prior["digest"] == body["digest"],
                    "操作标识属于其他请求"
                );
                ensure!(
                    prior["status"] == "completed",
                    "远端结果尚未确认，禁止自动重发，请查看平台及操作记录"
                );
                return Ok(prior);
            }
            ensure!(body["reviewed"] == true, "请核对平台写入预览");
            for previous in app.store.entities("forge_operation")? {
                ensure!(
                    !(previous["project"] == scope.project
                        && previous["api_base"] == profile.api_base
                        && previous["repository"] == profile.repository
                        && matches!(previous["status"].as_str(), Some("unknown" | "executing"))),
                    "此项目平台操作 {} 结果未确认，请先核对回执",
                    previous["id"].as_str().unwrap_or("")
                );
            }
            let p = preview(app, scope, &profile, &revision, &body["request"]).await?;
            ensure!(
                body["digest"] == p["digest"],
                "平台状态或请求已变化，请重新预览"
            );
            let mut operation = json!({"id":operation_id,"project":scope.project,"thread":scope.thread,"root":scope.root,"provider":profile.provider,"api_base":profile.api_base,"repository":profile.repository,"digest":p["digest"],"action":body["request"]["action"],"expected_head":p["expected_head"],"created_at":now(),"status":"executing"});
            ensure!(
                app.store
                    .insert_if_absent("forge_operation", operation_id, &operation)?,
                "平台操作已登记，请核对记录"
            );
            let result=async{let response=response(&profile,reqwest::Method::POST,p["route"].as_str().unwrap_or(""),Some(&p["wire"])).await?;let (bytes,_)=read_bytes(response,RESPONSE_LIMIT,false).await?;let value:Value=serde_json::from_slice(&bytes).map_err(|_|anyhow::anyhow!("平台写入返回无效JSON"))?;Ok::<_,anyhow::Error>(json!({"id":value["id"],"number":if profile.provider=="github"{&value["number"]}else{&value["iid"]},"url":if profile.provider=="github"{&value["html_url"]}else{&value["web_url"]},"state":value["state"]}))}.await;
            operation["closed_at"] = json!(now());
            match result {
                Ok(result) => {
                    operation["status"] = json!("completed");
                    operation["result"] = result;
                    app.store
                        .put("forge_operation", operation_id, operation.clone())?;
                    Ok(operation)
                }
                Err(error) => {
                    operation["status"] = json!("unknown");
                    operation["error"] = json!(error.to_string());
                    app.store.put("forge_operation", operation_id, operation)?;
                    Err(error)
                }
            }
        }
        _ => anyhow::bail!("平台操作不存在"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::{Body, to_bytes},
        http::{Request, StatusCode},
        response::IntoResponse,
    };
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    #[derive(Default)]
    struct Remote {
        head: Mutex<String>,
        writes: Mutex<Vec<Value>>,
        auth: Mutex<Vec<(String, String)>>,
        fail: AtomicBool,
    }
    async fn remote(state: Arc<Remote>, request: Request<Body>) -> axum::response::Response {
        let path = request.uri().path().to_string();
        let method = request.method().clone();
        state.auth.lock().unwrap().push((
            request
                .headers()
                .get("authorization")
                .and_then(|h| h.to_str().ok())
                .unwrap_or("")
                .to_string(),
            request
                .headers()
                .get("private-token")
                .and_then(|h| h.to_str().ok())
                .unwrap_or("")
                .to_string(),
        ));
        let head = state.head.lock().unwrap().clone();
        if method == reqwest::Method::POST {
            let bytes = to_bytes(request.into_body(), 100000).await.unwrap();
            let value: Value = serde_json::from_slice(&bytes).unwrap();
            state.writes.lock().unwrap().push(value);
            return if state.fail.load(Ordering::SeqCst) {
                (StatusCode::INTERNAL_SERVER_ERROR, "private failure detail").into_response()
            } else {
                axum::Json(json!({"id":101,"number":10,"iid":10,"html_url":"https://github.com/owner/repo/pull/10","web_url":"https://gitlab.example/owner/repo/-/merge_requests/10","state":"open"})).into_response()
            };
        }
        let value = if path.ends_with("/files") {
            json!([{"filename":"sample.txt","patch":"@@ -1 +1 @@\n-old\n+new","additions":1,"deletions":1}])
        } else if path.ends_with("/diffs") {
            json!([{"old_path":"sample.txt","new_path":"sample.txt","diff":"@@ -1 +1 @@\n-old\n+new"}])
        } else if path.ends_with("/annotations") {
            json!([{"path":"sample.txt","start_line":1,"message":"fixture check"}])
        } else if path.ends_with("/check-runs") {
            json!({"total_count":1,"check_runs":[{"id":55,"head_sha":head,"status":"completed","conclusion":"failure"}]})
        } else if path.ends_with("/status") {
            json!({"total_count":0,"statuses":[]})
        } else if path.ends_with("/check-runs/55") {
            json!({"id":55,"head_sha":head,"output":{"annotations_count":1}})
        } else if path.ends_with("/pipelines") {
            json!([{"id":77,"sha":head,"status":"failed"}])
        } else if path.ends_with("/runs/77") {
            json!({"id":77,"head_sha":head})
        } else if path.ends_with("/pipelines/77") {
            json!({"id":77,"sha":head})
        } else if path.ends_with("/jobs") {
            if path.contains("/actions/") {
                json!({"total_count":1,"jobs":[{"id":88,"name":"fixture job"}]})
            } else {
                json!([{"id":88,"name":"fixture job"}])
            }
        } else if path.ends_with("/jobs/88") {
            json!({"id":88,"head_sha":head,"commit":{"id":head}})
        } else if path.ends_with("/logs") || path.ends_with("/trace") {
            return "x".repeat(LOG_LIMIT + 100).into_response();
        } else if path.ends_with("/branches/feature") {
            json!({"commit":{"sha":head,"id":head}})
        } else {
            json!({"id":9,"number":9,"iid":9,"head":{"sha":head,"ref":"feature"},"base":{"sha":"b".repeat(40),"ref":"main"},"sha":head,"diff_refs":{"head_sha":head,"base_sha":"b".repeat(40)},"source_branch":"feature","target_branch":"main","title":"Fixture PR","state":"open","changed_files":1,"html_url":"https://github.com/owner/repo/pull/9","web_url":"https://gitlab.example/owner/repo/-/merge_requests/9"})
        };
        axum::Json(value).into_response()
    }
    fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>, Scope, String)> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        std::fs::create_dir(&root)?;
        let git = |args: &[&str]| -> Result<Vec<u8>> {
            let output = std::process::Command::new("git")
                .args([
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(&root)
                .output()?;
            ensure!(output.status.success(), "fixture Git failed");
            Ok(output.stdout)
        };
        git(&["init"])?;
        std::fs::write(root.join("sample.txt"), "old\n")?;
        git(&["add", "sample.txt"])?;
        git(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-m",
            "fixture",
        ])?;
        let head = String::from_utf8(git(&["rev-parse", "HEAD"])?)?
            .trim()
            .to_owned();
        let app = Workbench::open(temp.path().join("data"), root)?;
        let scope = Scope {
            project: "default".into(),
            thread: String::new(),
            root: app.default_workspace.clone(),
        };
        Ok((temp, app, scope, head))
    }
    async fn service(state: Arc<Remote>) -> Result<(String, tokio::task::JoinHandle<()>)> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = format!("http://{}", listener.local_addr()?);
        let router = Router::new().fallback(move |request| remote(state.clone(), request));
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok((address, task))
    }
    #[test]
    fn credentials_and_endpoints_have_explicit_origin_boundaries() {
        for endpoint_url in [
            "http://enterprise.example/api",
            "https://user:secret@example.test/api",
            "https://example.test/api?token=secret",
            "https://example.test/api#fragment",
        ] {
            let p = Profile {
                api_base: endpoint_url.into(),
                repository: "owner/repo".into(),
                ..Default::default()
            };
            assert!(endpoint(&p).is_err());
        }
        for provider in ["github", "gitlab"] {
            let p = Profile {
                provider: provider.into(),
                api_base: "https://enterprise.example/api/v4".into(),
                repository: "owner/repo".into(),
                token: String::new(),
            };
            assert!(endpoint(&p).is_ok());
            assert_eq!(token(&p), None);
        }
        assert_eq!(encoded("group/subgroup/repo"), "group%2Fsubgroup%2Frepo");
    }
    #[tokio::test]
    async fn platform_operations_bind_heads_keep_scoped_secrets_and_never_replay_unknown_writes()
    -> Result<()> {
        let (_temp, app, scope, head) = fixture()?;
        let state = Arc::new(Remote::default());
        *state.head.lock().unwrap() = head.clone();
        let (base, server) = service(state.clone()).await?;
        let query = HashMap::new();
        for provider in ["github", "gitlab"] {
            let current = handle(&app, &scope, "GET", &["config"], &query, &Value::Null).await?;
            let settings=handle(&app,&scope,"PUT",&["config"],&query,&json!({"root":scope.root,"revision":current["revision"],"provider":provider,"api_base":base,"repository":"owner/repo","token":"fixture-project-token"})).await?;
            assert!(
                settings["has_token"] == true
                    && !settings.to_string().contains("fixture-project-token")
            );
            let request = json!({"root":scope.root,"action":"create_pr","expected_head":head,"head":"feature","base":"main","title":"Fixture change","body":"Reviewed body","draft":true});
            let prepared = handle(
                &app,
                &scope,
                "POST",
                &["preview"],
                &query,
                &json!({"request":request}),
            )
            .await?;
            assert!(state.writes.lock().unwrap().is_empty());
            *state.head.lock().unwrap() = "c".repeat(40);
            let operation_id = format!("operation-{provider}");
            let execute = json!({"operation_id":operation_id,"reviewed":true,"digest":prepared["digest"],"request":request});
            assert!(
                handle(&app, &scope, "POST", &["execute"], &query, &execute)
                    .await
                    .is_err()
            );
            assert!(state.writes.lock().unwrap().is_empty());
            *state.head.lock().unwrap() = head.clone();
            let completed = handle(&app, &scope, "POST", &["execute"], &query, &execute).await?;
            assert_eq!(completed["status"], "completed");
            assert_eq!(state.writes.lock().unwrap().len(), 1);
            assert_eq!(
                handle(&app, &scope, "POST", &["execute"], &query, &execute).await?,
                completed
            );
            assert_eq!(state.writes.lock().unwrap().len(), 1);
            let source = handle(
                &app,
                &scope,
                "POST",
                &["snapshot"],
                &query,
                &json!({"root":scope.root,"number":9}),
            )
            .await?;
            assert_eq!(source["head_sha"], head);
            let preview = crate::git_review::preview(
                &app,
                &scope,
                source["id"].as_str().unwrap(),
                "sample.txt",
            )
            .await?;
            let comment_id = format!("review-{provider}");
            app.store.put("review_comment",&comment_id,json!({"id":comment_id,"project":scope.project,"root":scope.root,"source_id":source["id"],"path":"sample.txt","line":1,"side":"new","digest":preview["digest"],"text":"fixture review"}))?;
            let request = json!({"root":scope.root,"action":"publish_review","expected_head":head,"number":9,"body":"Summary","comment_ids":[comment_id]});
            let prepared = handle(
                &app,
                &scope,
                "POST",
                &["preview"],
                &query,
                &json!({"request":request}),
            )
            .await?;
            assert!(
                prepared["wire"]["body"]
                    .as_str()
                    .unwrap()
                    .contains("fixture review")
            );
            let q = HashMap::from([("head".into(), head.clone())]);
            let checks = handle(
                &app,
                &scope,
                "GET",
                &["prs", "9", "checks"],
                &q,
                &Value::Null,
            )
            .await?;
            assert_eq!(checks["checks"].as_array().unwrap().len(), 1);
            let jobs = handle(
                &app,
                &scope,
                "GET",
                &["runs", "77", "jobs"],
                &q,
                &Value::Null,
            )
            .await?;
            assert_eq!(jobs["jobs"][0]["id"], 88);
            let logs = handle(
                &app,
                &scope,
                "GET",
                &["jobs", "88", "logs"],
                &q,
                &Value::Null,
            )
            .await?;
            assert_eq!(logs["text"].as_str().unwrap().len(), LOG_LIMIT);
            assert_eq!(logs["truncated"], true);
            if provider == "github" {
                let notes = handle(
                    &app,
                    &scope,
                    "GET",
                    &["checks", "55", "annotations"],
                    &q,
                    &Value::Null,
                )
                .await?;
                assert_eq!(notes["annotations"][0]["message"], "fixture check")
            }
            let wrong = HashMap::from([("head".into(), "d".repeat(40))]);
            assert!(
                handle(
                    &app,
                    &scope,
                    "GET",
                    &["jobs", "88", "logs"],
                    &wrong,
                    &Value::Null
                )
                .await
                .is_err()
            );
            state.fail.store(true, Ordering::SeqCst);
            let opid = format!("unknown-{provider}");
            let execute = json!({"operation_id":opid,"reviewed":true,"digest":prepared["digest"],"request":request});
            assert!(
                handle(&app, &scope, "POST", &["execute"], &query, &execute)
                    .await
                    .is_err()
            );
            let count = state.writes.lock().unwrap().len();
            assert!(
                handle(&app, &scope, "POST", &["execute"], &query, &execute)
                    .await
                    .is_err()
            );
            assert_eq!(state.writes.lock().unwrap().len(), count);
            assert_eq!(
                app.store.entity("forge_operation", &opid)?.unwrap()["status"],
                "unknown"
            );
            handle(
                &app,
                &scope,
                "POST",
                &["operations", &opid, "reconcile"],
                &query,
                &json!({"root":scope.root,"reviewed":true,"outcome":"applied"}),
            )
            .await?;
            state.fail.store(false, Ordering::SeqCst);
            state.writes.lock().unwrap().clear();
        }
        assert!(state.auth.lock().unwrap().iter().any(|(auth,private)|auth=="Bearer fixture-project-token"&&private.is_empty()));
        assert!(
            state
                .auth
                .lock()
                .unwrap()
                .iter()
                .any(|(auth, private)| auth.is_empty() && private == "fixture-project-token")
        );
        server.abort();
        Ok(())
    }
}
