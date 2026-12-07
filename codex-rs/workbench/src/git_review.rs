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
/// Reverse only a server-generated, current worktree patch; never touch the index.
pub async fn revert(app: &Workbench, scope: &Scope, body: &Value) -> Result<Value> {
    use std::io::Read;
    ensure!(
        body["staged"] != true && body["source_id"].is_null(),
        "仅可还原未暂存的工作文件"
    );
    let raw = body["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少文件路径"))?;
    let path = scope.path(app, raw)?;
    crate::workspace::reject_symlinks(app, scope, raw)?;
    let index = PathBuf::from(
        String::from_utf8(
            git(
                &scope.root,
                &["rev-parse", "--path-format=absolute", "--git-path", "index"],
            )
            .await?,
        )?
        .trim(),
    );
    let lock_path = PathBuf::from(format!("{}.lock", index.display()));
    let _lock = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
        .map_err(|_| anyhow::anyhow!("Git 索引正在被其他操作使用，请稍后刷新重试"))?;
    let _guard = IndexGuard {
        lock: lock_path,
        temporary: index.with_file_name(format!("workbench-revert-{}", uuid::Uuid::new_v4())),
        owns_lock: true,
    };
    let preview = crate::workspace::diff(app, scope, raw, false).await?;
    ensure!(
        body["digest"].is_string() && body["digest"] == preview["digest"],
        "Git 差异已变化，请刷新后重试"
    );
    ensure!(preview["conflict"] != true, "请先处理文件合并冲突");
    let file = preview["status"]["files"]
        .as_array()
        .and_then(|files| files.iter().find(|f| f["path"] == raw))
        .ok_or_else(|| anyhow::anyhow!("文件没有变更"))?;
    ensure!(
        file["untracked"] == true || file["worktree"] != " ",
        "文件没有未暂存变更"
    );
    fn current(path: &std::path::Path) -> Result<Option<Vec<u8>>> {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) => {
                ensure!(
                    metadata.is_file() && !metadata.is_symlink(),
                    "仅可还原普通文件"
                );
                let mut bytes = Vec::new();
                std::fs::File::open(path)?
                    .take((crate::workspace::TEXT_LIMIT + 1) as u64)
                    .read_to_end(&mut bytes)?;
                ensure!(
                    bytes.len() <= crate::workspace::TEXT_LIMIT,
                    "文件超过 1 MB，请使用外部 Git 工具"
                );
                Ok(Some(bytes))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
    let original = current(&path)?;
    ensure!(
        body["hunk_id"].is_null() || body["hunk_id"].is_string(),
        "差异块标识无效"
    );
    let entry = if file["untracked"] == true {
        None
    } else {
        let records = git(&scope.root, &["ls-files", "--stage", "-z", "--", raw]).await?;
        let row = records
            .split(|b| *b == 0)
            .find(|row| !row.is_empty())
            .ok_or_else(|| anyhow::anyhow!("索引中没有可还原的文件"))?;
        let tab = row
            .iter()
            .position(|b| *b == b'\t')
            .ok_or_else(|| anyhow::anyhow!("Git 索引文件格式无效"))?;
        let (header, stored_path) = (&row[..tab], &row[tab + 1..]);
        ensure!(stored_path == raw.as_bytes(), "Git 索引路径不一致");
        let fields = std::str::from_utf8(header)?
            .split_whitespace()
            .collect::<Vec<_>>();
        ensure!(
            fields.len() == 3 && fields[2] == "0" && matches!(fields[0], "100644" | "100755"),
            "此文件类型不可在界面还原"
        );
        Some((fields[0].to_owned(), fields[1].to_owned()))
    };
    let mut index_mode = if original.is_none() {
        entry.as_ref().map(|(mode, _)| mode.clone())
    } else {
        None
    };
    let restored = if file["untracked"] == true {
        ensure!(
            body["delete_untracked"] == true && body["hunk_id"].is_null(),
            "请确认删除未跟踪文件"
        );
        None
    } else if body["hunk_id"].is_string() {
        let position = preview["hunks"]
            .as_array()
            .and_then(|hunks| hunks.iter().position(|h| h["id"] == body["hunk_id"]))
            .ok_or_else(|| anyhow::anyhow!("差异块无效，请刷新后重试"))?;
        let patch = patches(preview["diff"].as_str().unwrap_or(""))[position]
            .1
            .clone();
        let parsed = diffy::Patch::from_str(&patch)?;
        let reversed = parsed.reverse();
        Some(
            diffy::apply(
                std::str::from_utf8(original.as_deref().unwrap_or_default())?,
                &reversed,
            )?
            .into_bytes(),
        )
    } else {
        let (mode, blob) = entry
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("索引中没有可还原的文件"))?;
        index_mode = Some(mode.clone());
        let bytes = git(&scope.root, &["cat-file", "blob", blob]).await?;
        ensure!(
            bytes.len() <= crate::workspace::TEXT_LIMIT,
            "文件超过 1 MB，请使用外部 Git 工具"
        );
        Some(bytes)
    };
    let latest = crate::workspace::diff(app, scope, raw, false).await?;
    ensure!(
        preview["digest"] == latest["digest"],
        "Git 差异已变化，请刷新后重试"
    );
    ensure!(
        scope.path(app, raw)? == path && current(&path)? == original,
        "文件已被其他操作修改，请刷新后重试"
    );
    crate::workspace::reject_symlinks(app, scope, raw)?;
    if let Some(restored) = restored {
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("文件父目录无效"))?;
        std::fs::create_dir_all(parent)?;
        crate::workspace::reject_symlinks(app, scope, raw)?;
        let temporary = parent.join(format!(".workbench-revert-{}", uuid::Uuid::new_v4()));
        let result = (|| -> Result<()> {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temporary)?;
            file.write_all(&restored)?;
            file.sync_all()?;
            if original.is_some() {
                std::fs::set_permissions(&temporary, std::fs::metadata(&path)?.permissions())?;
            }
            #[cfg(unix)]
            if let Some(mode) = index_mode.as_deref() {
                use std::os::unix::fs::PermissionsExt;
                let permissions = if original.is_some() {
                    std::fs::metadata(&temporary)?.permissions().mode()
                } else {
                    0o644
                };
                std::fs::set_permissions(
                    &temporary,
                    std::fs::Permissions::from_mode(if mode == "100755" {
                        permissions | 0o111
                    } else {
                        permissions & !0o111
                    }),
                )?;
            }
            ensure!(
                scope.path(app, raw)? == path && current(&path)? == original,
                "文件已被其他操作修改，请刷新后重试"
            );
            crate::workspace::reject_symlinks(app, scope, raw)?;
            if original.is_some() {
                std::fs::rename(&temporary, &path)?;
            } else {
                std::fs::hard_link(&temporary, &path)?;
            }
            Ok(())
        })();
        let _ = std::fs::remove_file(&temporary);
        result?;
    } else {
        ensure!(original.is_some(), "未跟踪文件已不存在");
        std::fs::remove_file(&path)?;
    }
    git_status(app, scope).await
}

pub async fn review_diff(
    app: &Workbench,
    scope: &Scope,
    query: &HashMap<String, String>,
) -> Result<Value> {
    use std::io::Read;
    ensure!(
        query.get("mode").map(String::as_str) == Some("uncommitted"),
        "差异模式无效"
    );
    let path = query.get("path").map(String::as_str).unwrap_or("");
    let mut preview = crate::workspace::diff(app, scope, path, false).await?;
    let file = preview["status"]["files"]
        .as_array()
        .and_then(|files| files.iter().find(|f| f["path"] == path))
        .ok_or_else(|| anyhow::anyhow!("文件不在当前差异中"))?;
    let has_head = git(&scope.root, &["rev-parse", "--verify", "HEAD"])
        .await
        .is_ok();
    let text = if file["untracked"] == true {
        preview["diff"].as_str().unwrap_or("").to_owned()
    } else if has_head {
        String::from_utf8_lossy(
            &git(
                &scope.root,
                &[
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-renames",
                    "HEAD",
                    "--",
                    path,
                ],
            )
            .await?,
        )
        .into_owned()
    } else {
        let selected = scope.path(app, path)?;
        let bytes = if selected.is_file() {
            let mut bytes = Vec::new();
            std::fs::File::open(selected)?
                .take((crate::workspace::TEXT_LIMIT + 1) as u64)
                .read_to_end(&mut bytes)?;
            bytes
        } else {
            Vec::new()
        };
        ensure!(
            bytes.len() <= crate::workspace::TEXT_LIMIT,
            "文件超过 1 MB，请使用外部 Git 工具"
        );
        if bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
            "Binary file".into()
        } else {
            let content = std::str::from_utf8(&bytes)?;
            let mut patch = format!(
                "diff --git a/{path} b/{path}\nnew file\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
                content.lines().count()
            );
            for line in content.split_inclusive('\n') {
                patch.push('+');
                patch.push_str(line);
                if !line.ends_with('\n') {
                    patch.push_str("\n\\ No newline at end of file\n");
                }
            }
            patch
        }
    };
    ensure!(
        preview["digest"] == crate::workspace::diff(app, scope, path, false).await?["digest"],
        "Git 差异已变化，请刷新后重试"
    );
    preview["digest"] = json!(sha(
        format!("uncommitted:{}:{text}", preview["digest"]).as_bytes()
    ));
    preview["diff"] = json!(text);
    preview["hunks"] = json!([]);
    preview["comments"] = json!([]);
    preview["mode"] = json!("uncommitted");
    Ok(preview)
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
    let remotes = String::from_utf8(git(&scope.root, &["remote"]).await?)?;
    let mut default_branch = None;
    for remote in remotes.lines().filter(|remote| !remote.is_empty()) {
        let symbolic = git(
            &scope.root,
            &[
                "symbolic-ref",
                "--quiet",
                &format!("refs/remotes/{remote}/HEAD"),
            ],
        )
        .await
        .ok()
        .and_then(|raw| String::from_utf8(raw).ok())
        .map(|s| s.trim().to_owned());
        let candidates = symbolic.into_iter().chain([
            format!("refs/remotes/{remote}/main"),
            format!("refs/remotes/{remote}/master"),
        ]);
        if let Some(reference) = candidates.into_iter().find(|candidate| {
            candidate.starts_with(&format!("refs/remotes/{remote}/"))
                && branches.lines().any(|branch| branch == candidate)
        }) {
            default_branch = Some(reference.trim_start_matches("refs/remotes/").to_owned());
            break;
        }
    }
    Ok(
        json!({"branches":branches.lines().collect::<Vec<_>>(),"commits":commits,"default_branch":default_branch}),
    )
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
    let working_tree = kind == "branch" && source["working_tree"] == true;
    let head = oid(
        scope,
        if working_tree {
            "HEAD"
        } else {
            source["head_ref"].as_str().unwrap_or("HEAD")
        },
    )
    .await?;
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
    let mut name_args = vec!["diff", "--name-status", "-z", "--no-renames", &base];
    if !working_tree {
        name_args.push(&head);
    }
    name_args.push("--");
    let names = git(&scope.root, &name_args).await?;
    let mut files = Vec::new();
    let mut hidden = 0;
    let count_refs = if working_tree {
        vec![base.as_str()]
    } else {
        vec![base.as_str(), head.as_str()]
    };
    let counts = crate::workspace::git_surface::numstat(scope, &count_refs).await?;
    let records: Vec<_> = names.split(|v| *v == 0).filter(|v| !v.is_empty()).collect();
    ensure!(records.len().is_multiple_of(2), "Git 文件状态格式无效");
    for record in records.chunks_exact(2) {
        let raw = record[1];
        if let Ok(path) = std::str::from_utf8(raw)
            && scope.path(app, path).is_ok()
        {
            let count = counts.get(path).copied().unwrap_or_default();
            files.push(json!({"path":path,"change_kind":std::str::from_utf8(record[0])?,"additions":count.additions,"deletions":count.deletions,"binary":count.additions.is_none()||count.deletions.is_none()}));
        } else {
            hidden += 1;
        }
    }
    if working_tree {
        let current = git_status(app, scope).await?;
        for file in current["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|file| file["untracked"] == true)
        {
            let Some(path) = file["path"].as_str() else {
                continue;
            };
            let (count, limited) =
                crate::workspace::git_surface::new_file_counts(&scope.path(app, path)?)?;
            let existing = files.iter().position(|file| file["path"] == path);
            let mut value = json!({"path":path,"change_kind":if existing.is_some(){"M"}else{"A"},"untracked":true,"additions":count.additions,"deletions":count.deletions,"limited":limited,"binary":!limited&&count.additions.is_none()});
            if let Some(position) = existing {
                if !limited {
                    let patch = untracked_branch_patch(app, scope, &base, &value).await?;
                    if patch.is_empty() {
                        files.remove(position);
                        continue;
                    }
                    let mut additions = 0_u64;
                    let mut deletions = 0_u64;
                    let mut in_hunk = false;
                    for line in patch.lines() {
                        if line.starts_with("@@ ") {
                            in_hunk = true;
                        } else if in_hunk {
                            if line.starts_with('+') {
                                additions += 1;
                            } else if line.starts_with('-') {
                                deletions += 1;
                            }
                        }
                    }
                    value["binary"] = json!(patch.starts_with("Binary files "));
                    if value["binary"] != true {
                        value["additions"] = json!(additions);
                        value["deletions"] = json!(deletions);
                    } else {
                        value["additions"] = Value::Null;
                        value["deletions"] = Value::Null;
                    }
                }
                files[position] = value;
            } else {
                files.push(value);
            }
        }
    }
    source["base_sha"] = json!(base);
    source["head_sha"] = json!(head);
    source["generated_available"] =
        json!(crate::workspace::git_surface::generated(app, scope, &mut files).await?);
    source["files"] = json!(files);
    source["hidden"] = json!(hidden);
    source["additions"] = json!(
        source["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f["additions"].as_u64())
            .sum::<u64>()
    );
    source["deletions"] = json!(
        source["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f["deletions"].as_u64())
            .sum::<u64>()
    );
    Ok(source)
}

async fn untracked_branch_patch(
    app: &Workbench,
    scope: &Scope,
    base: &str,
    file: &Value,
) -> Result<String> {
    use std::io::Read;
    if file["limited"] == true {
        return Ok(String::new());
    }
    let path = file["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("Git 文件路径无效"))?;
    let selected = scope.path(app, path)?;
    let mut current = Vec::new();
    std::fs::File::open(selected)?
        .take((crate::workspace::TEXT_LIMIT + 1) as u64)
        .read_to_end(&mut current)?;
    ensure!(
        current.len() <= crate::workspace::TEXT_LIMIT,
        "文件超过 1 MB，请使用外部 Git 工具"
    );
    let added = file["change_kind"] == "A";
    let original = if added {
        Vec::new()
    } else {
        git(
            &scope.root,
            &["cat-file", "blob", &format!("{base}:{path}")],
        )
        .await?
    };
    if original == current && !added {
        return Ok(String::new());
    }
    if original.contains(&0)
        || current.contains(&0)
        || std::str::from_utf8(&original).is_err()
        || std::str::from_utf8(&current).is_err()
    {
        return Ok(format!("Binary files a/{path} and b/{path} differ\n"));
    }
    let mut options = diffy::DiffOptions::new();
    options
        .set_original_filename(if added {
            "/dev/null".into()
        } else {
            format!("a/{path}")
        })
        .set_modified_filename(format!("b/{path}"));
    let patch = options
        .create_patch(
            std::str::from_utf8(&original)?,
            std::str::from_utf8(&current)?,
        )
        .to_string();
    Ok(format!(
        "diff --git a/{path} b/{path}\n{}{patch}",
        if added { "new file mode 100644\n" } else { "" }
    ))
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
    } else if source["working_tree"] == true {
        if file["untracked"] == true {
            untracked_branch_patch(app, scope, source["base_sha"].as_str().unwrap_or(""), file)
                .await?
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
                        "--",
                        path,
                    ],
                )
                .await?,
            )
            .into_owned()
        }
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
                .map(|f| json!({"path":f["path"],"limited":f["limited"],"change_kind":f["change_kind"],"additions":f["additions"],"deletions":f["deletions"],"binary":f["binary"],"generated":f["generated"],"untracked":f["untracked"]}))
                .collect::<Vec<_>>())
            .unwrap_or_default()
    );
    Ok(
        json!({"source_id":id,"source":source,"root":scope.root,"path":path,"diff":text,"digest":digest,"comments":comments,"hunks":[],"conflict":false,"staged":false,"limited":limited}),
    )
}

/// Read a full side of the same immutable comparison shown in the Changes viewer.
pub async fn file_content(
    app: &Workbench,
    scope: &Scope,
    query: &HashMap<String, String>,
) -> Result<Value> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::io::Read;
    let path = query.get("path").map(String::as_str).unwrap_or("");
    let selected = scope.path(app, path)?;
    let side = query.get("side").map(String::as_str).unwrap_or("new");
    ensure!(matches!(side, "old" | "new"), "差异文件侧无效");
    let staged = query.get("staged").is_some_and(|s| s == "true");
    let source_id = query.get("source_id").filter(|id| !id.is_empty());
    let uncommitted = query.get("mode").map(String::as_str) == Some("uncommitted");
    ensure!(!uncommitted || source_id.is_none(), "差异来源与模式不一致");
    let preview = if let Some(id) = source_id {
        preview(app, scope, id, path).await?
    } else if uncommitted {
        review_diff(app, scope, query).await?
    } else {
        crate::workspace::diff(app, scope, path, staged).await?
    };
    if let Some(digest) = query.get("digest") {
        ensure!(preview["digest"] == *digest, "Git 差异已变化，请刷新后重试")
    }
    if preview["source"]["kind"] == "pr" {
        return Ok(
            json!({"content":"","limited":true,"binary":false,"reason":"pr-content-unavailable","digest":preview["digest"],"content_type":null,"data_url":null}),
        );
    }
    let mut absent = false;
    let spec = if source_id.is_some() {
        let source = &preview["source"];
        let file = source["files"]
            .as_array()
            .and_then(|files| files.iter().find(|f| f["path"] == path))
            .ok_or_else(|| anyhow::anyhow!("文件不在当前差异中"))?;
        absent = (side == "old" && file["change_kind"] == "A")
            || (side == "new" && file["change_kind"] == "D");
        if source["working_tree"] == true && side == "new" {
            None
        } else {
            Some(format!(
                "{}:{path}",
                source[if side == "old" {
                    "base_sha"
                } else {
                    "head_sha"
                }]
                .as_str()
                .unwrap_or("")
            ))
        }
    } else {
        let file = preview["status"]["files"]
            .as_array()
            .and_then(|files| files.iter().find(|f| f["path"] == path))
            .ok_or_else(|| anyhow::anyhow!("文件不在当前差异中"))?;
        if uncommitted {
            if side == "old" {
                absent = file["untracked"] == true
                    || file["index"] == "A"
                    || git(&scope.root, &["rev-parse", "--verify", "HEAD"])
                        .await
                        .is_err();
                Some(format!("HEAD:{path}"))
            } else {
                None
            }
        } else if staged {
            absent =
                (side == "old" && file["index"] == "A") || (side == "new" && file["index"] == "D");
            Some(if side == "old" {
                format!("HEAD:{path}")
            } else {
                format!(":{path}")
            })
        } else if side == "old" {
            absent = file["untracked"] == true || file["index"] == "D";
            Some(format!(":{path}"))
        } else {
            None
        }
    };
    let bytes = if absent {
        Vec::new()
    } else if let Some(spec) = spec {
        git(&scope.root, &["cat-file", "blob", &spec]).await?
    } else if selected.is_file() {
        let mut bytes = Vec::new();
        std::fs::File::open(&selected)?
            .take((crate::workspace::TEXT_LIMIT + 1) as u64)
            .read_to_end(&mut bytes)?;
        bytes
    } else {
        Vec::new()
    };
    let latest = if let Some(id) = source_id {
        self::preview(app, scope, id, path).await?
    } else if uncommitted {
        review_diff(app, scope, query).await?
    } else {
        crate::workspace::diff(app, scope, path, staged).await?
    };
    ensure!(
        preview["digest"] == latest["digest"],
        "Git 差异已变化，请刷新后重试"
    );
    let limited = bytes.len() > crate::workspace::TEXT_LIMIT;
    let binary = bytes.contains(&0) || std::str::from_utf8(&bytes).is_err();
    let content = if limited || binary {
        ""
    } else {
        std::str::from_utf8(&bytes)?
    };
    let content_type = if limited {
        None
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
        Some("image/webp")
    } else if bytes.starts_with(b"%PDF-") {
        Some("application/pdf")
    } else {
        None
    };
    let data_url =
        content_type.map(|mime| format!("data:{mime};base64,{}", STANDARD.encode(&bytes)));
    Ok(
        json!({"content":content,"limited":limited,"binary":binary,"digest":preview["digest"],"content_type":content_type,"data_url":data_url}),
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
            files.push(json!({"path":raw,"previous_path":old,"status":f["status"],"change_kind":match f["status"].as_str(){Some("added")=>"A",Some("removed")=>"D",Some("renamed")=>"R",_=>"M"},"additions":f["additions"],"deletions":f["deletions"],"binary":patch.is_empty(),"diff":format!("--- a/{old}\n+++ b/{raw}\n{patch}\n"),"limited":patch.is_empty() || patch.lines().filter(|l|l.starts_with('+')).count() as u64 != f["additions"].as_u64().unwrap_or(u64::MAX) || patch.lines().filter(|l|l.starts_with('-')).count() as u64 != f["deletions"].as_u64().unwrap_or(u64::MAX)}));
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
            let source = json!({"id":id,"project":scope.project,"thread_id":scope.thread,"root":scope.root,"kind":body["kind"],"working_tree":body["kind"]=="branch"&&body["working_tree"]==true,"base_ref":body["base_ref"],"head_ref":if body["kind"]=="commit" {oid(scope,head).await?}else{head.to_string()},"title":if body["kind"]=="commit" {format!("提交 {head}")}else{format!("{} → {head}",body["base_ref"].as_str().unwrap_or(""))}});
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
