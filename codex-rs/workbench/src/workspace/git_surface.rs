//! Read-only Changes surface statistics and explicitly authorized repository selection.
use super::{Scope, TEXT_LIMIT, git, git_status, git_with, project_roots};
use crate::Workbench;
use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Default, Serialize)]
pub(crate) struct Counts {
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
}

impl Counts {
    fn zero() -> Self {
        Self {
            additions: Some(0),
            deletions: Some(0),
        }
    }
    fn binary(self) -> bool {
        self.additions.is_none() || self.deletions.is_none()
    }
}

/// `--no-renames -z` guarantees one literal path per record, including tabs/newlines.
pub(crate) async fn numstat(scope: &Scope, refs: &[&str]) -> Result<HashMap<String, Counts>> {
    let mut args = vec![
        "diff",
        "--numstat",
        "-z",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
    ];
    args.extend_from_slice(refs);
    args.push("--");
    let raw = git(&scope.root, &args).await?;
    parse_numstat(&raw)
}

fn parse_numstat(raw: &[u8]) -> Result<HashMap<String, Counts>> {
    let mut result = HashMap::new();
    for row in raw.split(|b| *b == 0).filter(|row| !row.is_empty()) {
        let mut fields = row.splitn(3, |b| *b == b'\t');
        let (Some(added), Some(removed), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            anyhow::bail!("Git 行数统计格式无效")
        };
        let Ok(path) = std::str::from_utf8(path) else {
            continue;
        };
        fn count(bytes: &[u8]) -> Result<Option<u64>> {
            if bytes == b"-" {
                return Ok(None);
            }
            Ok(Some(std::str::from_utf8(bytes)?.parse()?))
        }
        result.insert(
            path.to_owned(),
            Counts {
                additions: count(added)?,
                deletions: count(removed)?,
            },
        );
    }
    Ok(result)
}

/// Attribute values come from Git, not filename guesses. Never query hidden paths.
pub(crate) async fn generated(app: &Workbench, scope: &Scope, files: &mut [Value]) -> Result<bool> {
    let paths = files
        .iter()
        .filter_map(|file| file["path"].as_str())
        .filter(|path| scope.path(app, path).is_ok())
        .collect::<Vec<_>>();
    let mut input = Vec::new();
    for path in &paths {
        input.extend_from_slice(path.as_bytes());
        input.push(0);
    }
    let mut marked = HashSet::new();
    let allowed = paths.iter().copied().collect::<HashSet<_>>();
    if !paths.is_empty() {
        let raw = git_with(
            &scope.root,
            &["check-attr", "-z", "--stdin", "linguist-generated"],
            None,
            Some(&input),
        )
        .await?;
        let mut records = raw.split(|b| *b == 0).collect::<Vec<_>>();
        if records.last().is_some_and(|row| row.is_empty()) {
            records.pop();
        }
        ensure!(records.len().is_multiple_of(3), "Git 属性结果格式无效");
        for row in records.chunks_exact(3) {
            if row[1] == b"linguist-generated" && matches!(row[2], b"set" | b"true") {
                let path = std::str::from_utf8(row[0])?;
                if allowed.contains(path) {
                    marked.insert(path.to_owned());
                }
            }
        }
    }
    for file in files {
        file["generated"] = json!(
            file["path"]
                .as_str()
                .is_some_and(|path| marked.contains(path))
        );
    }
    Ok(!marked.is_empty())
}

async fn root(path: &Path) -> Result<Option<PathBuf>> {
    match git(path, &["rev-parse", "--show-toplevel"]).await {
        Ok(bytes) => Ok(Some(
            PathBuf::from(std::str::from_utf8(&bytes)?.trim()).canonicalize()?,
        )),
        Err(error)
            if error.to_string().contains("not a git repository")
                || error.to_string().contains("不是 git 仓库") =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

pub(crate) async fn repositories(app: &Workbench, scope: &Scope) -> Result<Value> {
    let mut repositories = Vec::new();
    let base = Scope::resolve(app, &scope.project, &scope.thread)?;
    for folder in project_roots::scoped(app, &base.project, &base.root)? {
        if root(&folder.path).await?.as_ref() != Some(&folder.path)
            || repositories
                .iter()
                .any(|v: &Value| v["root"].as_str() == folder.path.to_str())
        {
            continue;
        }
        let branch = git(&folder.path, &["symbolic-ref", "--short", "HEAD"])
            .await
            .ok()
            .map(|b| String::from_utf8_lossy(&b).trim().to_string())
            .unwrap_or_else(|| "detached HEAD".into());
        repositories.push(json!({"root":folder.path,"name":folder.path.file_name().unwrap_or_default().to_string_lossy(),"branch":branch}));
    }
    Ok(json!({"repositories":repositories,"selected_root":scope.root}))
}

pub(crate) async fn select(app: &Workbench, scope: &Scope, requested: &str) -> Result<Scope> {
    let selected = PathBuf::from(requested);
    ensure!(
        selected.is_absolute() && selected.canonicalize()? == selected,
        "仓库目录无效或已重定向"
    );
    ensure!(
        project_roots::scoped(app, &scope.project, &scope.root)?
            .iter()
            .any(|folder| folder.path == selected),
        "仓库不属于当前项目授权目录"
    );
    ensure!(
        root(&selected).await?.as_ref() == Some(&selected),
        "请选择已授权的 Git 仓库根目录"
    );
    Ok(Scope {
        project: scope.project.clone(),
        thread: scope.thread.clone(),
        root: selected,
    })
}

pub(crate) async fn init(app: &Workbench, scope: &Scope, body: &Value) -> Result<Value> {
    ensure!(body["reviewed"] == true, "请确认创建 Git 仓库");
    ensure!(root(&scope.root).await?.is_none(), "此目录已属于 Git 仓库");
    git(&scope.root, &["-c", "init.templateDir=", "init"]).await?;
    status(app, scope).await
}

pub(crate) fn new_file_counts(path: &Path) -> Result<(Counts, bool)> {
    if !path.is_file() {
        return Ok((Counts::zero(), false));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take((TEXT_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > TEXT_LIMIT {
        return Ok((Counts::default(), true));
    }
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Ok((Counts::default(), false));
    };
    if bytes.contains(&0) {
        return Ok((Counts::default(), false));
    }
    Ok((
        Counts {
            additions: Some(text.lines().count() as u64),
            deletions: Some(0),
        },
        false,
    ))
}

pub(crate) async fn status(app: &Workbench, scope: &Scope) -> Result<Value> {
    let detected = root(&scope.root).await?;
    if detected.as_ref() != Some(&scope.root) {
        return Ok(
            json!({"root":scope.root,"repository":false,"reason":if detected.is_none(){"not-git-repository"}else{"repository-root-outside-scope"},"branch":"","files":[],"hidden":0,"additions":0,"deletions":0,"index_additions":0,"index_deletions":0,"worktree_additions":0,"worktree_deletions":0,"metrics_complete":true,"generated_available":false}),
        );
    }
    let mut status = git_status(app, scope).await?;
    let has_head = git(&scope.root, &["rev-parse", "--verify", "HEAD"])
        .await
        .is_ok();
    let worktree = numstat(scope, &[]).await?;
    let index = numstat(scope, &["--cached"]).await?;
    let combined = if has_head {
        numstat(scope, &["HEAD"]).await?
    } else {
        HashMap::new()
    };
    let mut totals = [0_u64; 6];
    let mut metrics_complete = true;
    for file in status["files"].as_array_mut().into_iter().flatten() {
        let raw = file["path"].as_str().unwrap_or("");
        let mut work = worktree.get(raw).copied().unwrap_or_else(Counts::zero);
        let indexed = index.get(raw).copied().unwrap_or_else(Counts::zero);
        let mut all = combined.get(raw).copied().unwrap_or_else(Counts::zero);
        let mut limited = false;
        if file["untracked"] == true || !has_head {
            let (current, truncated) = new_file_counts(&scope.path(app, raw)?)?;
            limited = truncated;
            all = current;
            if file["untracked"] == true {
                work = current
            }
        }
        let values = [
            all.additions,
            all.deletions,
            indexed.additions,
            indexed.deletions,
            work.additions,
            work.deletions,
        ];
        let uncommitted = file["untracked"] == true
            || combined.contains_key(raw)
            || (!has_head && scope.root.join(raw).is_file());
        for (sum, value) in totals.iter_mut().zip(values) {
            *sum += value.unwrap_or(0)
        }
        metrics_complete &= !limited;
        for (key, value) in [
            "additions",
            "deletions",
            "index_additions",
            "index_deletions",
            "worktree_additions",
            "worktree_deletions",
        ]
        .into_iter()
        .zip(values)
        {
            file[key] = json!(value)
        }
        file["binary"] = json!(!limited && (all.binary() || indexed.binary() || work.binary()));
        file["limited"] = json!(limited);
        file["uncommitted"] = json!(uncommitted);
    }
    for (key, value) in [
        "additions",
        "deletions",
        "index_additions",
        "index_deletions",
        "worktree_additions",
        "worktree_deletions",
    ]
    .into_iter()
    .zip(totals)
    {
        status[key] = json!(value)
    }
    status["repository"] = json!(true);
    status["metrics_complete"] = json!(metrics_complete);
    status["metrics_basis"] = json!(if has_head { "head" } else { "empty-tree" });
    let generated_available = generated(
        app,
        scope,
        status["files"]
            .as_array_mut()
            .ok_or_else(|| anyhow::anyhow!("Git 文件列表无效"))?,
    )
    .await?;
    status["generated_available"] = json!(generated_available);
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numstat_keeps_literal_paths_and_binary_unknowns() -> Result<()> {
        let rows = parse_numstat(b"3\t2\twith\ttab\nnewline\0-\t-\tbinary\0")?;
        assert_eq!(rows["with\ttab\nnewline"].additions, Some(3));
        assert_eq!(rows["with\ttab\nnewline"].deletions, Some(2));
        assert!(rows["binary"].binary());
        assert!(parse_numstat(b"not-stat\0").is_err());
        Ok(())
    }
}
