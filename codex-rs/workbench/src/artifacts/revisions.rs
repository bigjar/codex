//! Bounded local immutable source versions, shared only within the same project/root/path scope.
use crate::{
    Workbench,
    types::{now, sha},
    workspace::Scope,
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
fn belongs(scope: &Scope, raw: &str, record: &Value) -> bool {
    record["project_id"] == scope.project
        && record["root"] == json!(scope.root)
        && record["path"] == raw
}
fn root(app: &Workbench) -> Result<std::path::PathBuf> {
    let path = app.data.join("artifact-revisions");
    super::latex::safe_directory(&path)?;
    Ok(path)
}
fn valid(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|value| value.is_ascii_hexdigit())
}
pub(super) fn remember(
    app: &Workbench,
    scope: &Scope,
    raw: &str,
    bytes: &[u8],
    state: &str,
) -> Result<()> {
    let version = sha(bytes);
    let id = sha(json!([scope.project, scope.root, raw, version])
        .to_string()
        .as_bytes());
    let directory = root(app)?;
    let file = directory.join(&id);
    if let Some(mut record) = app.store.entity("artifact_revision", &id)? {
        ensure!(
            belongs(scope, raw, &record) && record["version"] == version,
            "产物版本身份冲突"
        );
        ensure!(
            file.canonicalize()? == file
                && !std::fs::symlink_metadata(&file)?.is_symlink()
                && sha(&super::read_file(&file)?) == version,
            "产物版本快照已变化"
        );
        if state == "saved" && record["state"] != "saved" {
            record["state"] = json!("saved");
            record["saved_at"] = json!(now());
            app.store.put("artifact_revision", &id, record)?;
        }
        return Ok(());
    }
    crate::config::atomic_write(&file, bytes, true)?;
    app.store.put("artifact_revision",&id,json!({"id":id,"project_id":scope.project,"root":scope.root,"path":raw,"version":version,"size":bytes.len(),"actor_thread":scope.thread,"state":state,"captured_at":now()}))?;
    // A bounded local revision cache: 64 actual immutable files globally, <=320 MB at the artifact limit.
    let mut records = app.store.entities("artifact_revision")?;
    records.sort_by(|a, b| b["captured_at"].as_str().cmp(&a["captured_at"].as_str()));
    for record in records.into_iter().skip(64) {
        if let Some(old) = record["id"].as_str().filter(|id| valid(id)) {
            if old == id {
                continue;
            }
            let oldfile = directory.join(old);
            if oldfile.is_file() && !std::fs::symlink_metadata(&oldfile)?.is_symlink() {
                std::fs::remove_file(oldfile)?;
            }
            app.store.delete("artifact_revision", old)?;
        }
    }
    Ok(())
}
pub fn handle(
    app: &Workbench,
    scope: &Scope,
    method: &str,
    parts: &[&str],
    body: &Value,
) -> Result<Value> {
    ensure!(
        Scope::resolve(app, &scope.project, &scope.thread)?.root == scope.root,
        "产物版本工作目录已变化"
    );
    let raw = body["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少版本产物路径"))?;
    let path = scope.path(app, raw)?;
    ensure!(super::supported(raw), "不支持此产物版本类型");
    if method == "GET" && parts.is_empty() {
        let bytes = super::read_file(&path)?;
        remember(app, scope, raw, &bytes, "observed")?;
        let mut records = app
            .store
            .entities("artifact_revision")?
            .into_iter()
            .filter(|record| belongs(scope, raw, record))
            .collect::<Vec<_>>();
        records.sort_by(|a, b| b["captured_at"].as_str().cmp(&a["captured_at"].as_str()));
        return Ok(
            json!({"path":raw,"root":scope.root,"current_version":sha(&bytes),"revisions":records,"notice":"同项目、同工作目录、同文件共享本机版本；全局最多64份不可变快照，最旧快照会过期。恢复会创建新的当前文件，仍检查当前版本。"}),
        );
    }
    let id = parts
        .first()
        .filter(|id| valid(id))
        .ok_or_else(|| anyhow::anyhow!("版本身份无效"))?;
    let record = app
        .store
        .entity("artifact_revision", id)?
        .ok_or_else(|| anyhow::anyhow!("版本不存在或已过期"))?;
    ensure!(
        belongs(scope, raw, &record),
        "产物版本不属于当前文件或工作目录"
    );
    let file = root(app)?.join(id);
    ensure!(
        file.canonicalize()? == file && !std::fs::symlink_metadata(&file)?.is_symlink(),
        "产物版本路径已变化"
    );
    let bytes = super::read_file(&file)?;
    ensure!(sha(&bytes) == record["version"], "产物版本内容已变化");
    match (method, parts) {
        ("GET", [_]) => {
            let mut view = super::parse(raw, &bytes)?;
            use base64::Engine;
            view["data"] = json!(base64::engine::general_purpose::STANDARD.encode(bytes));
            view["revision"] = record;
            Ok(view)
        }
        ("POST", [_, "restore"]) => {
            scope.writable(app, body)?;
            ensure!(body["reviewed"] == true, "请明确确认恢复旧版本");
            let original = super::read_file(&path)?;
            ensure!(
                body["version"] == sha(&original),
                "当前产物版本已变化；保留草稿，重新读取后再恢复"
            );
            super::commit_bytes(app, scope, raw, &original, &bytes)?;
            let mut view = super::view(app, scope, raw)?;
            view["restored_from"] = json!(id);
            Ok(view)
        }
        _ => anyhow::bail!("产物版本请求无效"),
    }
}
