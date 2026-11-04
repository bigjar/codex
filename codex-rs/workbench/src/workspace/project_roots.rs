//! Explicit project directory grants. Secondary roots never contribute config.
use crate::{Workbench, runtime::RunContext, types::Permission};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Folder {
    pub id: String,
    pub path: PathBuf,
}
/// Snapshot the reviewed directory grants and the identities behind their paths.
/// Directory mtimes are deliberately excluded: ordinary file writes do not
/// change authority. Replacing a directory at the same canonical path does.
pub fn fingerprint(app: &Workbench, project_id: &str, root: &Path) -> Result<String> {
    let project = app
        .store
        .entity("project", project_id)?
        .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
    ensure!(project["closed"] != true, "项目已关闭");
    let roots = folders(app, &project)?;
    let mut identities = Vec::new();
    let mut ids = std::collections::HashSet::new();
    fn identity(path: &Path) -> Result<Value> {
        let metadata = std::fs::metadata(path)?;
        ensure!(
            metadata.is_dir() && path.canonicalize()? == path,
            "项目目录身份无效"
        );
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            json!([metadata.dev(), metadata.ino()])
        };
        #[cfg(not(unix))]
        let identity = json!(
            metadata
                .created()?
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
                .to_string()
        );
        Ok(identity)
    }
    for folder in roots {
        ensure!(
            crate::types::valid_id(&folder.id) && ids.insert(folder.id.clone()),
            "项目目录授权标识无效"
        );
        identities
            .push(json!({"id":folder.id,"path":folder.path,"identity":identity(&folder.path)?}));
    }
    Ok(crate::types::sha(
        json!([
            1,
            project_id,
            project["primary_folder_id"],
            project["projectless"],
            identities,
            root,
            identity(root)?
        ])
        .to_string()
        .as_bytes(),
    ))
}
/// Call under the configuration gate immediately before a reviewed mutation.
pub fn check_reviewed_scope(app: &Workbench, scope: &super::Scope, body: &Value) -> Result<()> {
    if let Some(value) = body
        .get("expected_workspace")
        .filter(|value| !value.is_null())
    {
        let expected = value
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("审核目录无效"))?;
        ensure!(scope.root == Path::new(expected), "工作目录与审核时不一致");
    }
    if let Some(value) = body
        .get("expected_project_fingerprint")
        .filter(|value| !value.is_null())
    {
        let expected = value
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("项目授权指纹无效"))?;
        ensure!(
            fingerprint(app, &scope.project, &scope.root)? == expected,
            "项目目录授权或身份与审核时不一致"
        );
    }
    Ok(())
}
fn canonical(app: &Workbench, raw: &str) -> Result<PathBuf> {
    ensure!(Path::new(raw).is_absolute(), "项目目录须为绝对路径");
    let path = Path::new(raw).canonicalize()?;
    ensure!(
        path.is_dir() && !path.starts_with(&app.data),
        "项目目录不可用或属于运行数据"
    );
    Ok(path)
}
pub fn folders(app: &Workbench, project: &Value) -> Result<Vec<Folder>> {
    let primary = project["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("项目目录无效"))?;
    if project["projectless"] == true {
        let id = project["scratch_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("无项目目录身份缺失"))?;
        ensure!(
            uuid::Uuid::parse_str(id).is_ok() && project["id"] == "projectless",
            "无项目目录身份无效"
        );
        let expected = app.data.join("worktrees/projectless").join(id);
        ensure!(
            Path::new(primary) == expected && expected.canonicalize()? == expected,
            "无项目目录被重定向"
        );
        return Ok(vec![Folder {
            id: "primary".into(),
            path: expected,
        }]);
    }
    let mut result = if let Some(folders) = project["folders"].as_array() {
        folders
            .iter()
            .map(|f| serde_json::from_value::<Folder>(f.clone()).map_err(Into::into))
            .collect::<Result<Vec<_>>>()?
    } else {
        vec![Folder {
            id: "primary".into(),
            path: PathBuf::from(primary),
        }]
    };
    ensure!(
        !result.is_empty() && result.len() <= 12,
        "项目支持1–12个目录"
    );
    for folder in &mut result {
        let resolved = canonical(app, folder.path.to_str().unwrap_or(""))?;
        ensure!(resolved == folder.path, "项目目录已被重定向，请重新添加");
    }
    let primary = PathBuf::from(primary);
    let selected = result
        .iter()
        .position(|f| f.path == primary)
        .ok_or_else(|| anyhow::anyhow!("主目录不属于项目"))?;
    result.swap(0, selected);
    Ok(result)
}
pub async fn configure(app: &Workbench, item: &mut Value, body: &Value) -> Result<()> {
    let Some(raw) = body.get("folders") else {
        return Ok(());
    };
    ensure!(
        item["projectless"] != true,
        "无项目聊天不能添加项目目录；请显式打开项目"
    );
    ensure!(body["reviewed"] == true, "请核对项目所有目录及读写授权");
    super::environments::ensure_ready(app, item["id"].as_str().unwrap_or(""))?;
    let raw = raw
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("folders须为数组"))?;
    ensure!(!raw.is_empty() && raw.len() <= 12, "项目支持1–12个目录");
    let prior = if let Some(values) = item["folders"].as_array() {
        values
            .iter()
            .map(|v| serde_json::from_value::<Folder>(v.clone()).map_err(Into::into))
            .collect::<Result<Vec<_>>>()?
    } else {
        vec![Folder {
            id: "primary".into(),
            path: PathBuf::from(item["path"].as_str().unwrap_or("")),
        }]
    };
    ensure!(!prior.is_empty(), "项目目录记录无效");
    let mut next = Vec::new();
    for value in raw {
        let path = canonical(
            app,
            value["path"]
                .as_str()
                .or_else(|| value.as_str())
                .unwrap_or(""),
        )?;
        ensure!(
            !next.iter().any(|f: &Folder| f.path == path),
            "项目目录不能重复"
        );
        let id = prior
            .iter()
            .find(|f| f.path == path)
            .map(|f| f.id.clone())
            .unwrap_or_else(|| crate::types::id("folder"));
        next.push(Folder { id, path });
    }
    let requested = body["primary_path"]
        .as_str()
        .map(|p| canonical(app, p))
        .transpose()?;
    let selected = body["primary_folder_id"]
        .as_str()
        .and_then(|id| next.iter().position(|f| f.id == id))
        .or_else(|| {
            requested
                .as_ref()
                .and_then(|p| next.iter().position(|f| &f.path == p))
        })
        .or_else(|| {
            next.iter()
                .position(|f| Some(f.path.as_path()) == item["path"].as_str().map(Path::new))
        })
        .unwrap_or(0);
    next.swap(0, selected);
    ensure!(
        requested.as_ref().is_none_or(|p| next[0].path == *p),
        "主目录不属于所选目录"
    );
    let paths = prior
        .iter()
        .chain(&next)
        .map(|f| f.path.as_path())
        .collect::<Vec<_>>();
    super::ensure_idle_paths(app, &paths).await?;
    super::ensure_settled_git(app, &paths)?;
    if next[0].path != prior[0].path {
        ensure!(
            !app.store
                .entities("worktree_binding")?
                .iter()
                .any(|b| b["source"].as_str() == prior[0].path.to_str()
                    && !matches!(b["status"].as_str(), Some("removed" | "archived"))),
            "请先归档或移除旧主目录的托管工作树再切换主目录"
        );
    }
    item["path"] = json!(next[0].path);
    item["primary_folder_id"] = json!(next[0].id);
    item["folders"] = serde_json::to_value(next)?;
    Ok(())
}
pub fn scoped(app: &Workbench, project: &str, root: &Path) -> Result<Vec<Folder>> {
    let item = app
        .store
        .entity("project", project)?
        .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
    let mut result = folders(app, &item)?;
    result[0].path = root.canonicalize()?;
    Ok(result)
}
pub fn resolve(
    app: &Workbench,
    project: &str,
    root: &Path,
    raw: &str,
    permission: Permission,
) -> Result<PathBuf> {
    let roots = scoped(app, project, root)?;
    if let Some(relative) = raw.strip_prefix("@root/") {
        let (id, path) = relative.split_once('/').unwrap_or((relative, "."));
        let selected = roots
            .iter()
            .find(|f| f.id == id)
            .ok_or_else(|| anyhow::anyhow!("附加目录授权已撤销或无效"))?;
        return crate::policy::safe_path(&selected.path, &app.data, path, permission);
    }
    if Path::new(raw).is_absolute()
        && let Some(selected) = roots
            .iter()
            .filter(|f| Path::new(raw).starts_with(&f.path))
            .max_by_key(|f| f.path.components().count())
    {
        return crate::policy::safe_path(&selected.path, &app.data, raw, permission);
    }
    crate::policy::safe_path(root, &app.data, raw, permission)
}
pub fn tool_path(ctx: &RunContext, raw: &str) -> Result<PathBuf> {
    tool_path_for(ctx, raw, false)
}
pub fn tool_path_for(ctx: &RunContext, raw: &str, write: bool) -> Result<PathBuf> {
    ensure!(
        !write || ctx.request.permission_mode != Permission::ReadOnly,
        "只读模式禁止修改"
    );
    let ordinary = resolve(
        &ctx.app,
        &ctx.request.workspace_id,
        &ctx.root,
        raw,
        ctx.request.permission_mode,
    );
    if ordinary.is_ok() || ctx.request.permission_mode == Permission::FullAccess {
        return ordinary;
    }
    let candidate = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        ctx.root.join(raw)
    };
    for grant in ctx.app.runtime.permissions.snapshot(ctx)?.paths {
        if (!write || grant.write)
            && let Ok(path) = crate::policy::safe_path(
                &grant.path,
                &ctx.app.data,
                candidate
                    .to_str()
                    .ok_or_else(|| anyhow::anyhow!("路径不是UTF-8"))?,
                Permission::WorkspaceWrite,
            )
        {
            return Ok(path);
        }
    }
    ordinary
}
pub fn display(app: &Workbench, project: &str, root: &Path, path: &Path) -> Result<String> {
    let roots = scoped(app, project, root)?;
    if let Ok(relative) = path.strip_prefix(root) {
        return Ok(relative.to_string_lossy().into());
    }
    let selected = roots
        .iter()
        .skip(1)
        .find(|f| path.starts_with(&f.path))
        .ok_or_else(|| anyhow::anyhow!("路径不在项目授权目录"))?;
    Ok(format!(
        "@root/{}/{}",
        selected.id,
        path.strip_prefix(&selected.path)?.to_string_lossy()
    ))
}
