//! Explicit user Git mutations with reviewed state and durable idempotency receipts.
use crate::{
    Workbench,
    types::{now, sha, valid_id},
    workspace::Scope,
    worktrees::git,
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};

async fn string(root: &std::path::Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8(git(root, args, None).await?)?
        .trim()
        .to_owned())
}
async fn state(scope: &Scope) -> Result<Value> {
    let head = string(&scope.root, &["rev-parse", "--verify", "HEAD"]).await?;
    let branch = string(&scope.root, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        .await
        .unwrap_or_default();
    let status = git(
        &scope.root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        None,
    )
    .await?;
    let index = string(&scope.root, &["write-tree"]).await?;
    let staged = git(&scope.root, &["diff", "--cached", "--stat"], None).await?;
    let remotes = string(&scope.root, &["remote"]).await?;
    Ok(
        json!({"root":scope.root,"head":head,"branch":branch,"status_digest":sha(&status),"clean":status.is_empty(),"index_tree":index,"staged":String::from_utf8_lossy(&staged),"remotes":remotes.lines().collect::<Vec<_>>()}),
    )
}

async fn request(scope: &Scope, body: &Value) -> Result<Value> {
    let action = body["action"].as_str().unwrap_or("");
    ensure!(
        matches!(action, "commit" | "branch" | "checkout" | "push"),
        "Git 交付动作无效"
    );
    let mut value = json!({"action":action});
    match action {
        "commit" => {
            let message = body["message"]
                .as_str()
                .filter(|s| !s.trim().is_empty() && s.len() <= 10000 && !s.contains('\0'))
                .ok_or_else(|| anyhow::anyhow!("提交说明须为1–10000字节"))?;
            value["message"] = json!(message);
            value["sign"] = json!(body["sign"] == true);
            if body["sign"] == true {
                let config = string(
                    &scope.root,
                    &[
                        "config",
                        "--get-regexp",
                        "^(gpg\\.|user\\.signingkey|commit\\.gpgsign)",
                    ],
                )
                .await
                .unwrap_or_default();
                value["signing_configuration"] = json!(config);
            }
        }
        "branch" | "checkout" | "push" => {
            let branch = body["branch"]
                .as_str()
                .filter(|s| {
                    !s.is_empty() && s.len() <= 240 && !s.starts_with('-') && !s.contains('\0')
                })
                .ok_or_else(|| anyhow::anyhow!("分支名无效"))?;
            git(&scope.root, &["check-ref-format", "--branch", branch], None).await?;
            value["branch"] = json!(branch);
            if action == "push" {
                let remote = body["remote"]
                    .as_str()
                    .filter(|s| !s.is_empty() && !s.starts_with('-') && s.len() <= 120)
                    .ok_or_else(|| anyhow::anyhow!("缺少已配置远端"))?;
                let names = string(&scope.root, &["remote"]).await?;
                ensure!(names.lines().any(|n| n == remote), "请选择仓库已配置远端");
                value["remote"] = json!(remote);
                let target = string(
                    &scope.root,
                    &["remote", "get-url", "--push", "--all", remote],
                )
                .await?;
                ensure!(!target.contains('\0'), "远端无效");
                ensure!(
                    target.lines().count() == 1,
                    "此远端有多个推送目标，请先配置单一目标后再预览"
                );
                // Persist a digest, never user credentials that may be embedded in a remote URL.
                value["remote_digest"] = json!(sha(target.as_bytes()));
            }
        }
        _ => {}
    }
    Ok(value)
}

pub async fn handle(
    app: &Workbench,
    scope: &Scope,
    method: &str,
    parts: &[&str],
    body: &Value,
) -> Result<Value> {
    if method == "GET" {
        let checkout =
            std::path::PathBuf::from(string(&scope.root, &["rev-parse", "--show-toplevel"]).await?)
                .canonicalize()?;
        let operations = app
            .store
            .entities("git_operation")?
            .into_iter()
            .filter(|v| {
                v["checkout_root"] == json!(checkout)
                    || v["root"].as_str().is_some_and(|r| {
                        crate::workspace::paths_overlap(std::path::Path::new(r), &checkout)
                    })
            })
            .collect::<Vec<_>>();
        return Ok(json!({"state":state(scope).await?,"operations":operations}));
    }
    ensure!(method == "POST", "Git 请求无效");
    scope.writable(app, body)?;
    let checkout =
        std::path::PathBuf::from(string(&scope.root, &["rev-parse", "--show-toplevel"]).await?)
            .canonicalize()?;
    crate::workspace::ensure_idle_paths(app, &[&checkout]).await?;
    if parts == ["resolve"] {
        let id = body["operation_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("操作标识缺失"))?;
        let mut record = app
            .store
            .entity("git_operation", id)?
            .ok_or_else(|| anyhow::anyhow!("操作回执不存在"))?;
        ensure!(
            record["checkout_root"] == json!(checkout)
                || record["root"]
                    .as_str()
                    .is_some_and(|r| crate::workspace::paths_overlap(
                        std::path::Path::new(r),
                        &checkout
                    )),
            "操作回执不属于此仓库"
        );
        ensure!(
            matches!(record["status"].as_str(), Some("unknown" | "executing")),
            "此操作无需核对"
        );
        let current = state(scope).await?;
        ensure!(
            body["reviewed"] == true && body["observed_head"] == current["head"],
            "请核对当前提交与远端结果后再确认"
        );
        let note = body["note"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 2000)
            .ok_or_else(|| anyhow::anyhow!("请填写本机/远端核对结论"))?;
        let previous = record.clone();
        record["status"] = json!("acknowledged");
        record["acknowledged_at"] = json!(now());
        record["verification_note"] = json!(note);
        record["observed_state"] = current;
        ensure!(
            app.store
                .compare_and_put("git_operation", id, &previous, &record)?,
            "操作回执变化，请刷新"
        );
        return Ok(record);
    }
    crate::workspace::ensure_settled_git(app, &[&checkout])?;
    let requested = request(scope, body).await?;
    let before = state(scope).await?;
    let digest = sha(json!([scope.project, scope.thread, requested, before])
        .to_string()
        .as_bytes());
    if parts == ["preview"] {
        return Ok(
            json!({"digest":digest,"request":requested,"state":before,"effect":match requested["action"].as_str(){Some("commit") if requested["sign"]==true=>"提交已暂存内容，调用预览中的签名程序；不自动暂存工作文件。",Some("commit")=>"只提交已暂存内容；本次不签名，不自动暂存工作文件。",Some("push")=>"向指定远端推送当前HEAD；禁止强制推送。",Some("checkout")=>"切换已存在分支；要求工作区干净。",_=>"在当前HEAD建立并切换到新分支。"}}),
        );
    }
    ensure!(
        parts.is_empty() && body["reviewed"] == true,
        "请先核对 Git 预览"
    );
    let operation = body["operation_id"]
        .as_str()
        .filter(|s| valid_id(s))
        .ok_or_else(|| anyhow::anyhow!("缺少 Git 操作标识"))?;
    let fingerprint = sha(
        json!([scope.project, scope.thread, requested, body["digest"]])
            .to_string()
            .as_bytes(),
    );
    if let Some(record) = app.store.entity("git_operation", operation)? {
        ensure!(
            record["fingerprint"] == fingerprint,
            "Git操作标识不能复用于不同请求"
        );
        ensure!(
            record["status"] == "completed",
            "Git结果未确认，请核对回执，禁止自动重试"
        );
        return Ok(record);
    }
    ensure!(
        body["digest"] == digest,
        "Git版本、暂存区或远端已变化，请重新预览"
    );
    ensure!(
        !app.terminals.has_root(&scope.root).await,
        "请先结束此目录的交互终端"
    );
    ensure!(
        !app.store
            .entities("git_operation")?
            .iter()
            .any(|v| (v["checkout_root"] == json!(checkout)
                || v["root"]
                    .as_str()
                    .is_some_and(|r| crate::workspace::paths_overlap(
                        std::path::Path::new(r),
                        &checkout
                    )))
                && matches!(v["status"].as_str(), Some("executing" | "unknown"))),
        "此仓库存在未确认 Git 操作，请先核对回执"
    );
    let mut record = json!({"id":operation,"project":scope.project,"thread_id":scope.thread,"root":scope.root,"checkout_root":checkout,"fingerprint":fingerprint,"request":requested,"before":before,"status":"executing","created_at":now()});
    let action = requested["action"].as_str().unwrap_or("");
    if action == "commit" {
        ensure!(
            !before["staged"].as_str().unwrap_or("").is_empty(),
            "没有已暂存变更"
        );
    }
    if action == "checkout" {
        ensure!(before["clean"] == true, "请先保存或提交工作文件再切换分支");
    }
    app.store.put("git_operation", operation, record.clone())?;
    let result = match action {
        "commit" => {
            git(
                &scope.root,
                &[
                    "-c",
                    if requested["sign"] == true {
                        "commit.gpgSign=true"
                    } else {
                        "commit.gpgSign=false"
                    },
                    "commit",
                    "-m",
                    requested["message"].as_str().unwrap_or(""),
                ],
                None,
            )
            .await
        }
        "branch" => {
            git(
                &scope.root,
                &["switch", "-c", requested["branch"].as_str().unwrap_or("")],
                None,
            )
            .await
        }
        "checkout" => {
            git(
                &scope.root,
                &["switch", "--", requested["branch"].as_str().unwrap_or("")],
                None,
            )
            .await
        }
        _ => {
            git(
                &scope.root,
                &[
                    "push",
                    "--porcelain",
                    requested["remote"].as_str().unwrap_or(""),
                    &format!(
                        "HEAD:refs/heads/{}",
                        requested["branch"].as_str().unwrap_or("")
                    ),
                ],
                None,
            )
            .await
        }
    };
    match result {
        Ok(output) => {
            record["status"] = json!("completed");
            record["output"] = json!(
                String::from_utf8_lossy(&output)
                    .chars()
                    .take(4000)
                    .collect::<String>()
            );
            record["after"] = state(scope).await?;
        }
        Err(error) => {
            record["status"] = json!("unknown");
            record["error"] = json!(error.to_string());
        }
    }
    record["closed_at"] = json!(now());
    app.store.put("git_operation", operation, record.clone())?;
    Ok(record)
}
