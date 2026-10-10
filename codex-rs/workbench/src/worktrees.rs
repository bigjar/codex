//! Explicit host operations. No model tool can merge or remove a workspace.
use crate::{
    Workbench,
    policy::Progress,
    runtime::{Budget, RunContext},
    types::RunRequest,
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};
use tokio::sync::Mutex;

pub async fn git(root: &Path, args: &[&str], index: Option<&Path>) -> Result<Vec<u8>> {
    let mut command = tokio::process::Command::new("git");
    command
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(args)
        .current_dir(root)
        .kill_on_drop(true);
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let output =
        tokio::time::timeout(std::time::Duration::from_secs(120), command.output()).await??;
    ensure!(
        output.status.success(),
        "Git 管理操作失败：{}",
        String::from_utf8_lossy(&output.stderr)
            .chars()
            .take(2000)
            .collect::<String>()
    );
    Ok(output.stdout)
}

pub async fn handle(
    app: Arc<Workbench>,
    method: &str,
    parts: &[&str],
    body: Value,
) -> Result<Value> {
    if method == "GET" && parts.is_empty() {
        return Ok(json!({"worktrees":app.store.entities("worktree_binding")?}));
    }
    let _gate = app.configuration_gate.acquire().await?;
    let id = parts
        .first()
        .ok_or_else(|| anyhow::anyhow!("缺少工作目录标识"))?;
    let mut item = app
        .store
        .entity("worktree_binding", id)?
        .ok_or_else(|| anyhow::anyhow!("worktree 不存在"))?;
    ensure!(item["status"] != "removed", "worktree 已移除");
    let root = std::path::PathBuf::from(item["root"].as_str().unwrap_or("")).canonicalize()?;
    let source = std::path::PathBuf::from(item["source"].as_str().unwrap_or("")).canonicalize()?;
    ensure!(
        root.parent() == Some(app.data.join("worktrees").as_path()),
        "worktree 登记身份不符"
    );
    let head = git(&root, &["rev-parse", "HEAD"], None).await?;
    let base = item["base"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("worktree 缺少原始版本，请人工核对"))?;
    ensure!(
        String::from_utf8_lossy(&head).trim() == base,
        "worktree 已有新提交，请人工核对"
    );
    let top = git(&root, &["rev-parse", "--show-toplevel"], None).await?;
    ensure!(
        Path::new(String::from_utf8_lossy(&top).trim()).canonicalize()? == root,
        "worktree 路径身份变化"
    );
    let source_head = git(&source, &["rev-parse", "HEAD"], None).await?;
    let source_status = git(&source, &["status", "--porcelain"], None).await?;
    let status = git(&root, &["status", "--porcelain", "--ignored"], None).await?;
    let index = app.data.join(crate::types::id("preview-index"));
    let patch = async {
        git(&root, &["read-tree", base], Some(&index)).await?;
        git(
            &root,
            &[
                "add",
                "-A",
                "--",
                ".",
                ":(glob,exclude)**/.env*",
                ":(glob,exclude)**/.agent-state/**",
                ":(glob,exclude)**/.agent-tmp/**",
                ":(exclude).agent-project.json",
            ],
            Some(&index),
        )
        .await?;
        git(
            &root,
            &["diff", "--cached", "--binary", "--no-ext-diff", base],
            Some(&index),
        )
        .await
    }
    .await;
    let _ = std::fs::remove_file(&index);
    let patch = patch?;
    ensure!(patch.len() <= 2_000_000, "差异超过2MB，请人工处理");
    let config = if source.join(".agent-project.json").exists() {
        serde_json::from_slice::<Value>(&std::fs::read(source.join(".agent-project.json"))?)?
    } else {
        json!({})
    };
    let setup = config.get("setup").cloned().unwrap_or(json!([]));
    ensure!(
        setup.as_array().is_some_and(|a| a.len() <= 10
            && a.iter()
                .all(|cmd| cmd.as_array().is_some_and(|argv| !argv.is_empty()
                    && argv
                        .iter()
                        .all(|s| s.as_str().is_some_and(|v| !v.contains('\0')))))),
        "初始化命令必须是最多10项 argv 数组"
    );
    let source_unchanged = String::from_utf8_lossy(&source_head).trim() == base;
    let digest = crate::types::sha(
        &[
            patch.as_slice(),
            status.as_slice(),
            source_head.as_slice(),
            source_status.as_slice(),
            setup.to_string().as_bytes(),
        ]
        .concat(),
    );
    if method == "GET" {
        item["diff"] = json!(String::from_utf8_lossy(&patch));
        item["digest"] = json!(digest);
        item["setup"] = setup;
        item["source_clean"] = json!(source_status.is_empty());
        item["source_unchanged"] = json!(source_unchanged);
        return Ok(item);
    }
    ensure!(
        method == "POST" && body["digest"] == digest,
        "工作目录或初始化命令已变化，请重新预览"
    );
    ensure!(
        !app.store.runs(None)?.iter().any(|r| matches!(
            r["status"].as_str(),
            Some("running" | "waiting")
        ) && (r["request"]["workspace"].as_str()
            == root.to_str()
            || r["request"]["workspace_source"].as_str() == source.to_str())),
        "相关工作区正在运行"
    );
    match body["action"].as_str() {
        Some("retain") => item["status"] = json!("retained"),
        Some("remove") => {
            ensure!(status.is_empty(), "目录含修改、未跟踪或忽略文件，拒绝移除");
            git(
                &source,
                &[
                    "worktree",
                    "remove",
                    root.to_str()
                        .ok_or_else(|| anyhow::anyhow!("工作目录路径编码无效"))?,
                ],
                None,
            )
            .await?;
            item["status"] = json!("removed");
        }
        Some("apply") => {
            ensure!(
                source_unchanged && source_status.is_empty(),
                "源目录版本已变化或已有修改，拒绝合入"
            );
            ensure!(!patch.is_empty(), "没有文件差异");
            let path = app.data.join(crate::types::id("patch"));
            std::fs::write(&path, &patch)?;
            let applied = async {
                git(
                    &source,
                    &[
                        "apply",
                        "--check",
                        path.to_str()
                            .ok_or_else(|| anyhow::anyhow!("补丁路径编码无效"))?,
                    ],
                    None,
                )
                .await?;
                git(
                    &source,
                    &[
                        "apply",
                        path.to_str()
                            .ok_or_else(|| anyhow::anyhow!("补丁路径编码无效"))?,
                    ],
                    None,
                )
                .await
            }
            .await;
            let _ = std::fs::remove_file(path);
            applied?;
            item["status"] = json!("applied");
        }
        Some("initialize") => {
            ensure!(
                !setup
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("初始化配置无效"))?
                    .is_empty(),
                "尚未配置初始化命令"
            );
            let request: RunRequest = serde_json::from_value(
                json!({"prompt":"用户已核对工作目录初始化命令","thread_id":"host-setup","permission_mode":"workspace-write","workspace_source":source}),
            )?;
            let model = app.model.lock().await.clone();
            let ctx = Arc::new(RunContext {
                app: app.clone(),
                rid: crate::types::id("setup"),
                request,
                root: root.clone(),
                cancel: tokio_util::sync::CancellationToken::new(),
                started: std::time::Instant::now(),
                progress: Mutex::new(Progress::default()),
                observed: Mutex::new(HashMap::new()),
                grants: Mutex::new(HashSet::new()),
                criteria: Mutex::new(Vec::new()),
                model,
                budget: Arc::new(std::sync::Mutex::new(Budget::default())),
                limit_reason: Mutex::new(None),
                used_tokens: std::sync::atomic::AtomicU64::new(0),
                capabilities: json!({}),
            });
            let mut log = Vec::new();
            for argv in setup
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("初始化配置无效"))?
            {
                let command = argv
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("初始化命令必须为 argv"))?
                    .iter()
                    .map(|s| {
                        s.as_str()
                            .map(|s| shell_words::quote(s).into_owned())
                            .ok_or_else(|| anyhow::anyhow!("初始化 argv 必须为字符串"))
                    })
                    .collect::<Result<Vec<_>>>()?
                    .join(" ");
                let result = crate::tools::execute_command_options(
                    ctx.clone(),
                    &command,
                    120,
                    ctx.cancel.clone(),
                    None,
                )
                .await?;
                let success = result["exit_code"] == 0;
                log.push(result);
                item["log"] = json!(log);
                app.store.put("worktree_binding", id, item.clone())?;
                ensure!(success, "初始化命令失败，输出已保存");
            }
            item["status"] = json!("initialized");
        }
        _ => anyhow::bail!("工作目录操作无效"),
    }
    app.store.put("worktree_binding", id, item.clone())?;
    Ok(item)
}
