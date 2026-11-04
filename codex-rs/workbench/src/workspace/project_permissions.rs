//! User-selected project defaults; separate from temporary turn/session grants.
use crate::{Workbench, types::Permission};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    permission_mode: Permission,
    full_access_approved: bool,
}

pub fn read(project: &Value) -> Value {
    let preset = serde_json::from_value::<Preset>(project["permission_preset"].clone())
        .ok()
        .filter(|p| {
            p.permission_mode != Permission::FullAccess
                || (p.full_access_approved && project["projectless"] != true)
        })
        .unwrap_or_default();
    json!({"permission_mode":preset.permission_mode,"full_access_approved":preset.permission_mode == Permission::FullAccess && preset.full_access_approved})
}

/// Caller holds the configuration gate, shared with project mutations.
pub fn save(app: &Workbench, id: &str, body: &Value) -> Result<Value> {
    let preset: Preset = serde_json::from_value(body.clone())?;
    ensure!(
        preset.permission_mode != Permission::FullAccess || preset.full_access_approved,
        "完全访问需要明确确认"
    );
    let mut project = app
        .store
        .entity("project", id)?
        .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
    ensure!(project["closed"] != true, "项目已关闭");
    ensure!(
        project["projectless"] != true || preset.permission_mode != Permission::FullAccess,
        "无项目聊天不支持完全访问"
    );
    super::project_roots::folders(app, &project)?;
    project["permission_preset"] = serde_json::to_value(preset)?;
    let saved = read(&project);
    project["permission_preset"] = saved.clone();
    app.store.put("project", id, project)?;
    Ok(saved)
}
