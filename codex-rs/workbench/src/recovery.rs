//! Domain-scoped crash and restart recovery executed during [`crate::Workbench::open`].
//!
//! Each subsystem owns a focused recovery pass that transitions in-flight durable
//! records to `unknown` or `interrupted` without blindly replaying external side effects.

use crate::store::Store;
use anyhow::Result;
use serde_json::json;
use std::path::Path;

/// Summary of entities transitioned during startup recovery.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RecoveryReport {
    pub integrations: usize,
    pub package_sources: usize,
    pub media: usize,
    pub connectors_and_oauth: usize,
    pub remote_hosts: usize,
    pub plugin_hooks: usize,
    pub mcp_apps: usize,
    pub background_jobs: usize,
    pub interactions: usize,
    pub queued_inputs: usize,
}

impl RecoveryReport {
    pub fn total(&self) -> usize {
        self.integrations
            + self.package_sources
            + self.media
            + self.connectors_and_oauth
            + self.remote_hosts
            + self.plugin_hooks
            + self.mcp_apps
            + self.background_jobs
            + self.interactions
            + self.queued_inputs
    }
}

/// Run all durable startup recovery passes in deterministic order.
pub fn recover_store(store: &Store, default_workspace: &Path) -> Result<RecoveryReport> {
    let report = RecoveryReport {
        integrations: recover_integrations(store)?,
        package_sources: recover_package_sources(store)?,
        media: recover_media(store)?,
        connectors_and_oauth: recover_connectors_and_oauth(store)?,
        remote_hosts: recover_remote_hosts(store)?,
        plugin_hooks: recover_plugin_hooks(store)?,
        mcp_apps: recover_mcp_apps(store)?,
        background_jobs: recover_background_jobs(store)?,
        interactions: recover_interactions(store)?,
        queued_inputs: recover_user_inputs(store)?,
    };
    ensure_default_project(store, default_workspace)?;
    Ok(report)
}

fn recover_integrations(store: &Store) -> Result<usize> {
    let mut recovered = 0;
    for mut operation in
        store.entities_with_field_in("integration_operation", "status", &["executing"])?
    {
        if operation["status"] == "executing"
            && matches!(
                operation["action"].as_str(),
                Some("install" | "configure" | "uninstall")
            )
        {
            operation["status"] = json!("unknown");
            operation["error"] = json!("宿主已重启，官方插件效果需只读核对，禁止自动重放");
            let oid = operation["id"].as_str().unwrap_or("").to_string();
            let key = format!("plugin:{}", operation["plugin_id"].as_str().unwrap_or(""));
            let mut changes = vec![(
                "integration_operation".into(),
                oid.clone(),
                operation.clone(),
            )];
            if let Some(mut lock) = store.entity("integration_lock", &key)?
                && lock["operation_id"] == oid
            {
                lock["status"] = json!("unknown");
                changes.push(("integration_lock".into(), key, lock));
            }
            store.put_entities(&changes)?;
            recovered += 1;
        }
    }
    Ok(recovered)
}

fn recover_package_sources(store: &Store) -> Result<usize> {
    let mut recovered = 0;
    for mut operation in
        store.entities_with_field_in("package_source_operation", "status", &["executing"])?
    {
        if operation["status"] == "executing" {
            operation["status"] = json!("unknown");
            operation["error"] = json!("宿主已重启，安装结果需核对；禁止自动重放");
            let id = operation["id"].as_str().unwrap_or("").to_owned();
            store.put("package_source_operation", &id, operation)?;
            recovered += 1;
        }
    }
    Ok(recovered)
}

fn recover_media(store: &Store) -> Result<usize> {
    let mut recovered = 0;
    for mut operation in store.entities_with_field_in("media_operation", "status", &["sent"])? {
        if operation["status"] == "sent" {
            operation["status"] = json!("unknown");
            operation["outcome_unknown"] = json!(true);
            operation["error"] =
                json!("宿主已重启；媒体服务是否完成或计费未知，请先核对，禁止自动重发");
            let id = operation["id"].as_str().unwrap_or("").to_owned();
            store.put("media_operation", &id, operation)?;
            recovered += 1;
        }
    }
    Ok(recovered)
}

fn recover_connectors_and_oauth(store: &Store) -> Result<usize> {
    let mut recovered = 0;
    for mut operation in
        store.entities_with_field_in("connector_launch", "status", &["executing"])?
    {
        if operation["status"] == "executing" {
            operation["status"] = json!("unknown");
            let id = operation["id"].as_str().unwrap_or("").to_owned();
            store.put("connector_launch", &id, operation)?;
            recovered += 1;
        }
    }
    for mut operation in store.entities_with_field_in(
        "connector_oauth",
        "status",
        &["starting", "waiting", "clearing"],
    )? {
        if matches!(
            operation["status"].as_str(),
            Some("starting" | "waiting" | "clearing")
        ) {
            operation["status"] = json!("unknown");
            if let Some(obj) = operation.as_object_mut() {
                obj.remove("authorization_url");
            }
            let id = operation["id"].as_str().unwrap_or("").to_owned();
            store.put("connector_oauth", &id, operation)?;
            recovered += 1;
        }
    }
    for kind in ["connector_oauth_relay", "remote_oauth_callback"] {
        for mut operation in store.entities_with_field_in(kind, "status", &["claimed"])? {
            if operation["status"] == "claimed" {
                operation["status"] = json!("unknown");
                operation["finished_at"] = json!(crate::types::now());
                let id = operation["id"].as_str().unwrap_or("").to_owned();
                store.put(kind, &id, operation)?;
                recovered += 1;
            }
        }
    }
    Ok(recovered)
}

fn recover_remote_hosts(store: &Store) -> Result<usize> {
    let mut recovered = 0;
    for mut owner in store.entities_with_field_in("remote_nested_owner", "status", &["active"])? {
        if owner["status"] == "active" {
            owner["status"] = json!("unknown");
            owner["updated_at"] = json!(crate::types::now());
            owner["error"] =
                json!("本机重启，未确认远端连接是否仍存活；请在远端核对，不自动重放关闭操作");
            let id = owner["id"].as_str().unwrap_or("").to_owned();
            store.put("remote_nested_owner", &id, owner)?;
            recovered += 1;
        }
    }
    Ok(recovered)
}

fn recover_plugin_hooks(store: &Store) -> Result<usize> {
    let mut recovered = 0;
    for mut item in
        store.entities_with_field_in("plugin_hook_model", "status", &["pending", "running"])?
    {
        if matches!(item["status"].as_str(), Some("pending" | "running")) {
            item["status"] = json!("interrupted");
            item["closed_at"] = json!(crate::types::now());
            item["error"] = json!("宿主重启，禁止自动重复检查模型调用");
            let id = item["id"].as_str().unwrap_or("").to_owned();
            store.put("plugin_hook_model", &id, item)?;
            recovered += 1;
        }
    }
    for mut item in
        store.entities_with_field_in("plugin_hook_async", "status", &["scheduled", "running"])?
    {
        if matches!(item["status"].as_str(), Some("scheduled" | "running")) {
            let evidence = store
                .calls(item["run_id"].as_str().unwrap_or(""))?
                .into_iter()
                .find(|c| c["call_id"] == item["call_id"])
                .unwrap_or(serde_json::Value::Null);
            item["status"] = json!("interrupted");
            item["outcome_unknown"] = json!(
                crate::plugin_hooks::asynchronous::can_have_unknown_effects(&item)
                    && (evidence["phase"] == "executing"
                        || evidence["result"]["outcome_unknown"] == true)
            );
            item["closed_at"] = json!(crate::types::now());
            item["result"] = json!({"error":"宿主重启，后台检查已中断，禁止自动重放"});
            let id = item["id"].as_str().unwrap_or("").to_owned();
            store.put("plugin_hook_async", &id, item)?;
            recovered += 1;
        }
    }
    for mut item in
        store.entities_with_field_in("plugin_hook_phase", "status", &["loading", "running"])?
    {
        if matches!(item["status"].as_str(), Some("loading" | "running")) {
            item["status"] = json!("interrupted");
            item["closed_at"] = json!(crate::types::now());
            item["result"] = json!({"error":"宿主重启，阶段已中断，禁止重放"});
            let id = item["id"].as_str().unwrap_or("").to_owned();
            store.put("plugin_hook_phase", &id, item)?;
            recovered += 1;
        }
    }
    Ok(recovered)
}

fn recover_mcp_apps(store: &Store) -> Result<usize> {
    let mut recovered = 0;
    for (kind, target_status) in [("mcp_app", "interrupted"), ("mcp_app_action", "unknown")] {
        for mut item in store.entities_with_field_in(kind, "status", &["loading", "running"])? {
            if matches!(item["status"].as_str(), Some("loading" | "running")) {
                item["status"] = json!(target_status);
                let id = item["id"].as_str().unwrap_or("").to_owned();
                store.put(kind, &id, item)?;
                recovered += 1;
            }
        }
    }
    Ok(recovered)
}

fn recover_background_jobs(store: &Store) -> Result<usize> {
    let mut recovered = 0;
    for (kind, field) in [
        ("job", "status"),
        ("memory_job", "status"),
        ("schedule", "last_status"),
    ] {
        for mut item in store.entities_with_field_in(kind, field, &["running"])? {
            if item[field] == "running" {
                item[field] = json!("interrupted");
                let id = item["id"].as_str().unwrap_or("").to_string();
                store.put(kind, &id, item)?;
                recovered += 1;
            }
        }
    }
    Ok(recovered)
}

fn recover_interactions(store: &Store) -> Result<usize> {
    let mut recovered = 0;
    for mut item in
        store.entities_with_field_in("interaction", "status", &["pending", "responding"])?
    {
        if matches!(item["status"].as_str(), Some("pending" | "responding")) {
            item["status"] = json!("interrupted");
            let id = item["id"].as_str().unwrap_or("").to_string();
            store.put("interaction", &id, item)?;
            recovered += 1;
        }
    }
    Ok(recovered)
}

fn recover_user_inputs(store: &Store) -> Result<usize> {
    let mut recovered = 0;
    for mut input in store.entities_with_field_in(
        "user_input",
        "status",
        &["pending", "sending", "delivering", "unknown", "sent"],
    )? {
        let mut modified = false;
        if input["status"] == "pending" && input["request"]["permission_mode"] == "full-access" {
            input["request"]["permission_mode"] = json!("workspace-write");
            input["request"]["full_access_approved"] = json!(false);
            let key = input["id"].as_str().unwrap_or("").to_string();
            store.put("user_input", &key, input.clone())?;
            modified = true;
        }
        if matches!(input["status"].as_str(), Some("sending" | "delivering")) {
            input["status"] = json!("unknown");
            let key = input["id"].as_str().unwrap_or("").to_string();
            store.put("user_input", &key, input.clone())?;
            modified = true;
        }
        if matches!(
            input["status"].as_str(),
            Some("pending" | "unknown" | "sent")
        ) {
            store.put(
                "queue_control",
                input["thread_id"].as_str().unwrap_or(""),
                json!({"paused":true,"reason":"应用已重启，请核对运行与队列后恢复"}),
            )?;
            modified = true;
        }
        if modified {
            recovered += 1;
        }
    }
    Ok(recovered)
}

fn ensure_default_project(store: &Store, workspace: &Path) -> Result<()> {
    if !store.has_any_entity("project")? {
        store.put(
            "project",
            "default",
            json!({
                "id": "default",
                "path": workspace,
                "name": workspace.file_name().unwrap_or_default().to_string_lossy(),
                "pinned": false,
                "closed": false,
                "available": true,
                "section": "",
                "description": ""
            }),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recover_store_transitions_inflight_records_and_seeds_default_project() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(&dir.path().join("recovery.sqlite"))?;
        store.put("media_operation", "m1", json!({"id":"m1","status":"sent"}))?;
        store.put(
            "media_operation",
            "m_done",
            json!({"id":"m_done","status":"completed"}),
        )?;
        store.put("interaction", "i1", json!({"id":"i1","status":"pending"}))?;
        store.put(
            "interaction",
            "i_done",
            json!({"id":"i_done","status":"completed"}),
        )?;
        store.put("schedule", "s1", json!({"id":"s1","last_status":"running"}))?;
        store.put(
            "schedule",
            "s_done",
            json!({"id":"s_done","last_status":"completed"}),
        )?;
        store.put(
            "user_input",
            "u1",
            json!({
                "id": "u1",
                "thread_id": "t1",
                "status": "pending",
                "request": {"permission_mode": "full-access", "full_access_approved": true}
            }),
        )?;
        store.put(
            "user_input",
            "u_done",
            json!({
                "id": "u_done",
                "thread_id": "t_done",
                "status": "completed",
                "request": {"permission_mode": "full-access", "full_access_approved": true}
            }),
        )?;

        let report = recover_store(&store, dir.path())?;
        assert_eq!(report.media, 1);
        assert_eq!(report.background_jobs, 1);
        assert_eq!(report.interactions, 1);
        assert_eq!(report.queued_inputs, 1);
        assert_eq!(
            store.entity("media_operation", "m1")?.unwrap()["status"],
            "unknown"
        );
        assert_eq!(
            store.entity("media_operation", "m_done")?.unwrap()["status"],
            "completed"
        );
        assert_eq!(
            store.entity("schedule", "s1")?.unwrap()["last_status"],
            "interrupted"
        );
        assert_eq!(
            store.entity("schedule", "s_done")?.unwrap()["last_status"],
            "completed"
        );
        assert_eq!(
            store.entity("interaction", "i1")?.unwrap()["status"],
            "interrupted"
        );
        assert_eq!(
            store.entity("interaction", "i_done")?.unwrap()["status"],
            "completed"
        );
        assert_eq!(
            store.entity("user_input", "u1")?.unwrap()["request"]["permission_mode"],
            "workspace-write"
        );
        assert_eq!(
            store.entity("user_input", "u_done")?.unwrap()["request"]["permission_mode"],
            "full-access"
        );
        assert_eq!(
            store.entity("queue_control", "t1")?.unwrap()["paused"],
            true
        );
        assert!(store.entity("queue_control", "t_done")?.is_none());
        assert!(store.entity("project", "default")?.is_some());
        Ok(())
    }
}
