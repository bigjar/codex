//! Recoverable, host-reviewed removal of managed checkouts. Snapshot refs are never GC'd here.
use crate::{
    Workbench,
    types::{id, now, sha},
    worktrees::{bound_root, git},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

fn text(bytes: Vec<u8>) -> Result<String> {
    Ok(String::from_utf8(bytes)?.trim().to_owned())
}

async fn idle(app: &Workbench, checkout: &Path, source: &Path) -> Result<()> {
    let top = PathBuf::from(text(
        git(source, &["rev-parse", "--show-toplevel"], None).await?,
    )?)
    .canonicalize()?;
    crate::workspace::ensure_idle_paths(app, &[checkout, &top]).await?;
    Ok(())
}

fn checkout_path(item: &Value) -> Result<PathBuf> {
    Ok(PathBuf::from(
        item["checkout_root"]
            .as_str()
            .or_else(|| item["root"].as_str())
            .ok_or_else(|| anyhow::anyhow!("工作目录路径缺失"))?,
    ))
}

async fn tree(app: &Workbench, checkout: &Path, head: &str) -> Result<String> {
    if let Ok(relative) = app.data.strip_prefix(checkout) {
        let relative = relative
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("私有数据路径编码无效"))?;
        ensure!(
            git(checkout, &["ls-files", "-z", "--", relative], None)
                .await?
                .is_empty()
                && git(
                    checkout,
                    &["check-ignore", "--quiet", "--no-index", "--", relative],
                    None
                )
                .await
                .is_ok(),
            "仓库包含未被Git忽略的工作台私有数据，请先将数据目录移到仓库外"
        );
    }
    let index = app.data.join(id("snapshot-index"));
    let result = async {
        git(checkout, &["read-tree", head], Some(&index)).await?;
        // A private index preserves the real staging state and captures deletions and untracked files.
        git(checkout, &["add", "-A", "--", "."], Some(&index)).await?;
        let entries = git(checkout, &["ls-files", "--stage", "-z"], Some(&index)).await?;
        ensure!(
            !entries
                .split(|b| *b == 0)
                .any(|e| e.starts_with(b"160000 ")),
            "含子模块或嵌套仓库，拒绝归档；请先单独保存"
        );
        text(git(checkout, &["write-tree"], Some(&index)).await?)
    }
    .await;
    let _ = std::fs::remove_file(index);
    result
}

/// Capture staging and working contents separately; no real index or working files are changed.
pub async fn transfer_snapshot(app: &Workbench, root: &Path) -> Result<Value> {
    use base64::Engine;
    let checkout = PathBuf::from(text(
        git(root, &["rev-parse", "--show-toplevel"], None).await?,
    )?)
    .canonicalize()?;
    let head = text(git(&checkout, &["rev-parse", "HEAD"], None).await?)?;
    let index = text(git(&checkout, &["write-tree"], None).await?)?;
    let working = tree(app, &checkout, &head).await?;
    let staged = git(
        &checkout,
        &["diff", "--binary", "--no-ext-diff", &head, &index],
        None,
    )
    .await?;
    let unstaged = git(
        &checkout,
        &["diff", "--binary", "--no-ext-diff", &index, &working],
        None,
    )
    .await?;
    ensure!(
        staged.len() + unstaged.len() <= 2_000_000,
        "目录衔接差异超过2 MB，请先提交"
    );
    Ok(
        json!({"checkout":checkout,"head":head,"index_tree":index,"working_tree":working,"staged_patch":base64::engine::general_purpose::STANDARD.encode(staged),"unstaged_patch":base64::engine::general_purpose::STANDARD.encode(unstaged)}),
    )
}

pub async fn save_transfer_backup(root: &Path, snapshot: &Value, operation: &str) -> Result<Value> {
    let head = snapshot["head"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("衔接备份缺少提交"))?;
    let staged = snapshot["index_tree"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("衔接备份缺少暂存树"))?;
    let working = snapshot["working_tree"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("衔接备份缺少工作树"))?;
    let index_commit = text(
        git(
            root,
            &[
                "-c",
                "user.name=NEXUS Workbench",
                "-c",
                "user.email=workbench@localhost",
                "-c",
                "commit.gpgSign=false",
                "commit-tree",
                staged,
                "-p",
                head,
                "-m",
                "Workbench handoff staging recovery",
            ],
            None,
        )
        .await?,
    )?;
    let commit = text(
        git(
            root,
            &[
                "-c",
                "user.name=NEXUS Workbench",
                "-c",
                "user.email=workbench@localhost",
                "-c",
                "commit.gpgSign=false",
                "commit-tree",
                working,
                "-p",
                &index_commit,
                "-m",
                "Workbench handoff working recovery",
            ],
            None,
        )
        .await?,
    )?;
    let reference = format!("refs/nexus/handoff/{}", sha(operation.as_bytes()));
    git(root, &["update-ref", &reference, &commit, ""], None).await?;
    Ok(
        json!({"reference":reference,"commit":commit,"index_commit":index_commit,"base":head,"index_tree":staged,"working_tree":working}),
    )
}

pub async fn apply_transfer(
    app: &Workbench,
    root: &Path,
    snapshot: &Value,
    reverse: bool,
) -> Result<()> {
    use base64::Engine;
    let checkout = PathBuf::from(text(
        git(root, &["rev-parse", "--show-toplevel"], None).await?,
    )?)
    .canonicalize()?;
    if reverse {
        ensure!(
            transfer_snapshot(app, root).await? == *snapshot,
            "源目录在衔接期间变化，保留双方目录，请核对"
        );
    } else {
        ensure!(
            git(
                &checkout,
                &["status", "--porcelain", "--untracked-files=all"],
                None
            )
            .await?
            .is_empty(),
            "目标目录有修改，禁止覆盖"
        );
        ensure!(
            text(git(&checkout, &["rev-parse", "HEAD"], None).await?)?
                == snapshot["head"].as_str().unwrap_or(""),
            "目标提交与已确认衔接版本不符"
        );
    }
    let order = if reverse {
        ["unstaged_patch", "staged_patch"]
    } else {
        ["staged_patch", "unstaged_patch"]
    };
    for field in order {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(snapshot[field].as_str().unwrap_or(""))?;
        if bytes.is_empty() {
            continue;
        }
        let path = app.data.join(id("handoff-patch"));
        std::fs::write(&path, bytes)?;
        if field == "staged_patch" {
            git(&checkout, &["update-index", "--refresh"], None).await?;
        }
        let mut args = vec!["apply", "--binary"];
        if reverse {
            args.push("--reverse");
        }
        if field == "staged_patch" {
            args.push("--index");
        }
        args.push(
            path.to_str()
                .ok_or_else(|| anyhow::anyhow!("补丁路径编码无效"))?,
        );
        let result = git(&checkout, &args, None).await;
        let _ = std::fs::remove_file(path);
        result?;
    }
    Ok(())
}

pub async fn preview(app: &Workbench, item: &Value) -> Result<Value> {
    let source = PathBuf::from(item["source"].as_str().unwrap_or("")).canonicalize()?;
    let identity = codex_git_utils::repository_identity(&source)
        .ok_or_else(|| anyhow::anyhow!("源仓库身份无效"))?;
    let checkout = checkout_path(item)?;
    if item["status"] == "archived" {
        let reference = item["snapshot"]["reference"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("恢复快照缺失"))?;
        ensure!(
            reference.starts_with("refs/nexus/worktree-snapshots/") && reference.len() <= 160,
            "恢复引用无效"
        );
        let commit = text(
            git(
                &source,
                &["rev-parse", "--verify", &format!("{reference}^{{commit}}")],
                None,
            )
            .await?,
        )?;
        ensure!(
            item["snapshot"]["commit"] == commit
                && item["snapshot"]["common_dir"] == json!(identity.common_dir),
            "恢复快照或仓库身份变化"
        );
        let exists = std::fs::symlink_metadata(&checkout).is_ok();
        let value = json!({"commit":commit,"reference":reference,"checkout":checkout,"destination_exists":exists,"common_dir":identity.common_dir});
        return Ok(
            json!({"digest":sha(value.to_string().as_bytes()),"status":"archived","can_restore":!exists,"snapshot":value}),
        );
    }
    let root = bound_root(app, item, &source)?;
    let top = PathBuf::from(text(
        git(&root, &["rev-parse", "--show-toplevel"], None).await?,
    )?)
    .canonicalize()?;
    ensure!(
        top == checkout && top != identity.primary_root.as_path(),
        "只允许归档登记的独立工作目录"
    );
    let head = text(git(&checkout, &["rev-parse", "HEAD"], None).await?)?;
    let ignored = git(
        &checkout,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
        ],
        None,
    )
    .await?;
    let ignored_count = ignored.split(|b| *b == 0).filter(|s| !s.is_empty()).count();
    let snapshot_tree = tree(app, &checkout, &head).await?;
    let value = json!({"root":root,"checkout":checkout,"head":head,"tree":snapshot_tree,"common_dir":identity.common_dir,"ignored_digest":sha(&ignored),"ignored_count":ignored_count});
    Ok(
        json!({"digest":sha(value.to_string().as_bytes()),"status":item["status"],"can_archive":ignored_count==0,"snapshot":value,"effect":"保存当前提交历史和全部跟踪/非忽略文件；恢复后这些内容位于快照提交，暂存分组不保留。忽略文件需先另行保存。"}),
    )
}

pub async fn handle(app: Arc<Workbench>, key: &str, method: &str, body: &Value) -> Result<Value> {
    let mut item = app
        .store
        .entity("worktree_binding", key)?
        .ok_or_else(|| anyhow::anyhow!("工作目录不存在"))?;
    if method == "POST" && body["action"] == "reconcile" {
        ensure!(body["reviewed"] == true, "请先核对目录与快照");
        let op = body["operation_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("操作标识缺失"))?;
        let mut record = app
            .store
            .entity("worktree_operation", op)?
            .ok_or_else(|| anyhow::anyhow!("快照回执不存在"))?;
        ensure!(
            record["binding_id"] == key
                && matches!(record["status"].as_str(), Some("executing" | "unknown")),
            "此回执无需核对"
        );
        let source = PathBuf::from(item["source"].as_str().unwrap_or("")).canonicalize()?;
        let checkout = checkout_path(&item)?;
        idle(&app, &checkout, &source).await?;
        if record["action"] == "archive" && !checkout.exists() {
            let snapshot = &record["snapshot"];
            let reference = snapshot["reference"]
                .as_str()
                .filter(|s| s.starts_with("refs/nexus/worktree-snapshots/"))
                .ok_or_else(|| anyhow::anyhow!("无可验证恢复引用，请人工调查"))?;
            let commit = text(git(&source, &["rev-parse", "--verify", reference], None).await?)?;
            ensure!(snapshot["commit"] == commit, "恢复引用变化，请人工调查");
            item["status"] = json!("archived");
            item["snapshot"] = snapshot.clone();
        } else if record["action"] == "restore" && checkout.exists() {
            let head = text(git(&checkout, &["rev-parse", "HEAD"], None).await?)?;
            ensure!(
                item["snapshot"]["commit"] == head,
                "恢复目录与快照不符，请人工调查"
            );
            item["status"] = json!("active");
            bound_root(&app, &item, &source)?;
        } else if checkout.exists() {
            bound_root(&app, &item, &source)?;
        } else {
            ensure!(
                item["status"] == "archived",
                "目录缺失且没有可验证快照，请人工调查"
            );
        }
        record["status"] = json!("acknowledged");
        record["acknowledged_at"] = json!(now());
        record["reconciled_binding"] = item.clone();
        app.store.put_entities(&[
            ("worktree_binding".into(), key.into(), item.clone()),
            ("worktree_operation".into(), op.into(), record),
        ])?;
        return Ok(item);
    }
    let p = preview(&app, &item).await?;
    if method == "GET" {
        return Ok(
            json!({"id":key,"root":item["root"],"source":item["source"],"status":item["status"],"diff":"","setup":[],"digest":p["digest"],"recovery":p}),
        );
    }
    let action = body["action"].as_str().unwrap_or("");
    ensure!(matches!(action, "archive" | "restore"), "快照动作无效");
    let operation = body["operation_id"]
        .as_str()
        .filter(|s| crate::types::valid_id(s))
        .ok_or_else(|| anyhow::anyhow!("快照操作缺少幂等标识"))?;
    let fingerprint = sha(json!([key, action, body["digest"]]).to_string().as_bytes());
    if let Some(saved) = app.store.entity("worktree_operation", operation)? {
        ensure!(
            saved["fingerprint"] == fingerprint,
            "操作标识不能用于不同请求"
        );
        ensure!(
            saved["status"] == "completed",
            "快照操作结果未确认，禁止自动重放，请核对回执"
        );
        return Ok(saved["result"].clone());
    }
    ensure!(
        !app.store
            .entities("worktree_operation")?
            .iter()
            .any(|v| v["binding_id"] == key
                && matches!(v["status"].as_str(), Some("unknown" | "executing"))),
        "此工作目录存在未确认快照操作，请先核对回执"
    );
    ensure!(
        body["digest"] == p["digest"],
        "工作目录或快照已变化，请重新预览"
    );
    let source = PathBuf::from(item["source"].as_str().unwrap_or("")).canonicalize()?;
    let checkout = checkout_path(&item)?;
    idle(&app, &checkout, &source).await?;
    crate::workspace::ensure_settled_git(&app, &[&checkout, &source])?;
    if action == "archive" {
        ensure!(
            item["status"] != "archived" && p["can_archive"] == true,
            "目录含忽略文件或已归档，请先另行保存"
        );
    } else {
        ensure!(
            item["status"] == "archived" && p["can_restore"] == true,
            "恢复目录已存在或尚未归档"
        );
    }
    let mut record = json!({"id":operation,"binding_id":key,"fingerprint":fingerprint,"action":action,"status":"executing","preview":p,"created_at":now()});
    app.store
        .put("worktree_operation", operation, record.clone())?;
    let result: Result<Value> = async {
        if action == "archive" {
            ensure!(item["status"] != "archived" && p["can_archive"]==true,"目录含忽略文件或已归档，请先另行保存");
            let tree = p["snapshot"]["tree"].as_str().ok_or_else(||anyhow::anyhow!("快照树缺失"))?;
            let head = p["snapshot"]["head"].as_str().unwrap_or("");
            let commit = text(git(&checkout,&["-c","user.name=NEXUS Workbench","-c","user.email=workbench@localhost","-c","commit.gpgSign=false","commit-tree",tree,"-p",head,"-m","Recoverable Workbench worktree snapshot"],None).await?)?;
            let reference = format!("refs/nexus/worktree-snapshots/{}",id("snapshot"));
            git(&source,&["update-ref",&reference,&commit,""],None).await?;
            let snapshot = json!({"reference":reference,"commit":commit,"head":head,"tree":tree,"common_dir":p["snapshot"]["common_dir"],"created_at":now()});
            record["snapshot"] = snapshot.clone();
            record["phase"] = json!("snapshot_saved");
            app.store.put("worktree_operation",operation,record.clone())?;
            ensure!(preview(&app,&item).await?["digest"] == p["digest"],"快照后工作目录变化，保留目录与快照，请核对");
            // Forced removal is permitted only after a complete durable snapshot and a fresh identity check.
            git(&source,&["worktree","remove","--force",checkout.to_str().ok_or_else(||anyhow::anyhow!("路径编码无效"))?],None).await?;
            item["status"] = json!("archived"); item["snapshot"] = snapshot;
        } else {
            ensure!(item["status"] == "archived" && p["can_restore"]==true,"恢复目录已存在或尚未归档");
            let managed = app.data.join("worktrees").canonicalize()?;
            ensure!(checkout.starts_with(&managed) && checkout != managed,"恢复路径越界");
            let parent = checkout.parent().ok_or_else(||anyhow::anyhow!("恢复路径无效"))?;
            if !parent.exists() { std::fs::create_dir(parent)?; }
            ensure!(parent.canonicalize()? == parent && parent.starts_with(&managed),"恢复父目录被链接或重定向");
            git(&source,&["worktree","add","--detach",checkout.to_str().ok_or_else(||anyhow::anyhow!("路径编码无效"))?,item["snapshot"]["commit"].as_str().unwrap_or("")],None).await?;
            if item["manager"]=="codex" {
                let manager = codex_worktree::WorktreeManager::new(codex_worktree::WorktreeSettings{root:managed,auto_cleanup_enabled:false,keep_count:codex_worktree::DEFAULT_WORKTREE_KEEP_COUNT});
                manager.bind_thread(&checkout,key)?;
            }
            item["status"] = json!("active");
            bound_root(&app,&item,&source)?;
        }
        item["updated_at"] = json!(now());
        record["status"] = json!("completed");record["result"] = item.clone();
        app.store.put_entities(&[("worktree_binding".into(),key.into(),item.clone()),("worktree_operation".into(),operation.into(),record.clone())])?;
        Ok(item.clone())
    }.await;
    if let Err(error) = &result {
        record["status"] = json!("unknown");
        record["error"] = json!(error.to_string());
        app.store.put("worktree_operation", operation, record)?;
    }
    result
}
