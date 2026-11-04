//! Read-only, user-operated preparation for a native external editor launch.
use crate::{Workbench, workspace::Scope};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;

pub fn target(app: &Workbench, scope: &Scope, query: &HashMap<String, String>) -> Result<Value> {
    let fingerprint =
        crate::workspace::project_roots::fingerprint(app, &scope.project, &scope.root)?;
    ensure!(
        query
            .get("expected_root")
            .is_some_and(|value| std::path::Path::new(value) == scope.root),
        "编辑器目录与已显示的目标不一致，请刷新文件列表"
    );
    ensure!(
        query.get("expected_project_fingerprint") == Some(&fingerprint),
        "编辑器项目目录授权或身份已变化，请刷新文件列表"
    );
    scope.writable(app, &json!({"root": scope.root}))?;
    let relative = query.get("path").map(String::as_str).unwrap_or(".");
    let path = scope.path(app, relative)?.canonicalize()?;
    let metadata = std::fs::metadata(&path)?;
    ensure!(
        metadata.is_file() || metadata.is_dir(),
        "请选择普通文件或目录"
    );
    let coordinate = |name: &str| -> Result<u64> {
        let value = query
            .get(name)
            .map(String::as_str)
            .unwrap_or("1")
            .parse::<u64>()?;
        ensure!((1..=10_000_000).contains(&value), "编辑器行列位置无效");
        Ok(value)
    };
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        json!({"device": metadata.dev().to_string(), "inode": metadata.ino().to_string()})
    };
    #[cfg(not(unix))]
    let identity = json!({"size": metadata.len()});
    Ok(
        json!({"project_id":scope.project,"thread_id":scope.thread,"root":scope.root,"project_fingerprint":fingerprint,
        "path":path,"relative_path":relative,"directory":metadata.is_dir(),"identity":identity,
        "location":{"line":coordinate("line")?,"column":coordinate("column")?},"remote":false}),
    )
}
