//! Read-only, host-authorized discovery for voice task coordination. A project
//! stored in the sidebar is not enough: every returned target resolves its
//! canonical grants/worktree and rejects closed, archived or redirected scopes.
use crate::{
    Workbench,
    workspace::{Scope, project_roots},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
const PAGE: usize = 50;
fn project(app: &Workbench, id: &str) -> Result<Value> {
    ensure!(crate::types::valid_id(id), "语音项目标识无效");
    let scope = Scope::resolve(app, id, "")?;
    let item = app
        .store
        .entity("project", id)?
        .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
    Ok(
        json!({"id":id,"name":item["name"].as_str().unwrap_or(id).chars().take(160).collect::<String>(),"projectless":item["projectless"]==true,"project_fingerprint":project_roots::fingerprint(app,id,&scope.root)?,"root":scope.root}),
    )
}
fn page(mut items: Vec<Value>, offset: usize, key: &str) -> Value {
    let total = items.len();
    let tail = items.split_off(offset.min(total));
    let next = (offset.saturating_add(PAGE) < total).then_some(offset + PAGE);
    let mut result = json!({"offset":offset,"limit":PAGE,"next_offset":next});
    result[key] = json!(tail.into_iter().take(PAGE).collect::<Vec<_>>());
    result
}
pub async fn read(app: &Workbench, query: &HashMap<String, String>) -> Result<Value> {
    let _gate = app.configuration_gate.acquire().await?;
    let offset = query
        .get("offset")
        .map(|value| value.parse::<usize>())
        .transpose()?
        .unwrap_or(0);
    ensure!(offset <= 1_000_000, "语音分页位置无效");
    match query.get("kind").map(String::as_str).unwrap_or("projects") {
        "projects" => {
            let mut values = app
                .store
                .entities("project")?
                .iter()
                .filter_map(|item| item["id"].as_str().and_then(|id| project(app, id).ok()))
                .collect::<Vec<_>>();
            values.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
            for value in &mut values {
                value.as_object_mut().map(|item| item.remove("root"));
            }
            Ok(page(values, offset, "projects"))
        }
        "tasks" | "target" => {
            let id = query.get("project_id").map(String::as_str).unwrap_or("");
            let mut selected = project(app, id)?;
            if query.get("kind").is_some_and(|kind| kind == "target") {
                let thread = query.get("thread_id").map(String::as_str).unwrap_or("");
                let scope = Scope::resolve(app, id, thread)?;
                selected["project_fingerprint"] =
                    json!(project_roots::fingerprint(app, id, &scope.root)?);
                selected["root"] = json!(scope.root);
                selected["thread_id"] = json!(scope.thread);
                return Ok(selected);
            }
            let runs = app.store.active_runs()?;
            let mut tasks = app.store.entities("thread")?.into_iter().filter(|thread| thread["workspace_id"]==id&&thread["role"].is_null()&&thread["archived"]!=true).filter(|thread| thread["id"].as_str().is_some_and(|thread| Scope::resolve(app,id,thread).is_ok())).map(|thread| {
                let active = runs.iter().find(|run| run["thread_id"]==thread["id"]&&matches!(run["status"].as_str(),Some("running"|"waiting")));
                json!({"id":thread["id"],"project_id":id,"title":thread["title"].as_str().unwrap_or("").chars().take(160).collect::<String>(),"status":active.map(|run|run["status"].clone()).unwrap_or(json!("idle")),"updated_at":thread["updated_at"]})
            }).collect::<Vec<_>>();
            tasks.sort_by(|a, b| {
                b["updated_at"]
                    .as_str()
                    .cmp(&a["updated_at"].as_str())
                    .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
            });
            selected.as_object_mut().map(|value| value.remove("root"));
            let mut result = page(tasks, offset, "tasks");
            result["project"] = selected;
            Ok(result)
        }
        _ => anyhow::bail!("语音目标发现类型无效"),
    }
}
