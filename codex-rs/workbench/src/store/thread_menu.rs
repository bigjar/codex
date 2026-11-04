use super::*;
use std::collections::{HashMap, HashSet};

// Surviving forks own their history/options separately. Keep their operation's
// identity and idempotent receipt, never the deleted endpoint's old snapshots.
fn workflow_receipt(value: &Value) -> Value {
    let mut receipt = json!({"deleted_endpoint_redacted":true});
    for field in [
        "id",
        "source_thread_id",
        "target_thread_id",
        "fingerprint",
        "status",
        "phase",
        "created_at",
        "completed_at",
    ] {
        if let Some(v) = value.get(field) {
            receipt[field] = v.clone();
        }
    }
    for (field, keys) in [
        (
            "request",
            &["action", "isolation", "before_run_id", "transfer_changes"][..],
        ),
        (
            "result",
            &[
                "operation_id",
                "thread_id",
                "action",
                "status",
                "workspace",
                "kernel_thread_id",
            ][..],
        ),
        ("native_result", &["id", "path", "cwd", "forkedFromId"][..]),
        ("worktree", &["id", "root", "status"][..]),
    ] {
        if value[field].is_object() {
            receipt[field] = json!({});
            for key in keys {
                if let Some(v) = value[field].get(*key) {
                    receipt[field][*key] = v.clone();
                }
            }
        }
    }
    receipt
}

impl Store {
    /// Runs shared by a surviving history view or parent receipt remain readable.
    pub(crate) fn thread_delete_basis(&self, thread: &str) -> Result<Value> {
        let threads = self.entities("thread")?;
        let rows: Vec<(String, String, Option<String>, bool)> = {
            let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
            let mut s = c.prepare("SELECT id,thread_id,parent_id,json_extract(request,'$.role') IS NOT NULL FROM runs ORDER BY id")?;
            s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut family = vec![thread.to_owned()];
        loop {
            let mut added = false;
            for item in &threads {
                let Some(id) = item["id"].as_str() else {
                    continue;
                };
                if family.iter().any(|v| v == id) {
                    continue;
                }
                let explicit = !item["role"].is_null()
                    && ["parent_thread_id", "parent_id"].iter().any(|key| {
                        item[*key]
                            .as_str()
                            .is_some_and(|parent| family.iter().any(|v| v == parent))
                    });
                let parent_run = rows.iter().any(|(_, owner, parent, role)| {
                    owner == id
                        && (*role || !item["role"].is_null())
                        && parent.as_ref().is_some_and(|parent| {
                            rows.iter()
                                .any(|(rid, root, _, _)| rid == parent && family.contains(root))
                        })
                });
                if explicit || parent_run {
                    family.push(id.to_owned());
                    added = true;
                }
            }
            if !added {
                break;
            }
        }
        let surviving: HashSet<String> = threads
            .into_iter()
            .filter_map(|v| {
                v["id"]
                    .as_str()
                    .filter(|id| !family.iter().any(|x| x == id))
                    .map(str::to_owned)
            })
            .collect();
        let mut referenced = HashSet::new();
        for id in &surviving {
            referenced.extend(self.visible_run_ids(id)?);
        }
        let parents: HashMap<_, _> = rows
            .iter()
            .map(|(id, _, parent, _)| (id.clone(), parent.clone()))
            .collect();
        let mut frontier: Vec<_> = referenced.iter().cloned().collect();
        while let Some(id) = frontier.pop() {
            if let Some(Some(parent)) = parents.get(&id)
                && referenced.insert(parent.clone())
            {
                frontier.push(parent.clone());
            }
        }
        let own: Vec<_> = rows
            .iter()
            .filter(|(_, owner, _, _)| family.contains(owner))
            .map(|(id, _, _, _)| id.clone())
            .collect();
        let shared: Vec<_> = own
            .iter()
            .filter(|id| referenced.contains(*id))
            .cloned()
            .collect();
        let purge: Vec<_> = own
            .into_iter()
            .filter(|id| !referenced.contains(id))
            .collect();
        Ok(json!({"thread_ids":family,"shared_runs":shared,"purge_runs":purge}))
    }

    /// The native deletion has completed. Commit product visibility and its receipt
    /// together, while keeping evidence referenced by other independent forks.
    pub(crate) fn finish_thread_delete(
        &self,
        thread: &str,
        operation: &str,
        receipt: Value,
    ) -> Result<()> {
        let basis = self.thread_delete_basis(thread)?;
        let family: HashSet<String> = serde_json::from_value(basis["thread_ids"].clone())?;
        let purge: HashSet<String> = serde_json::from_value(basis["purge_runs"].clone())?;
        let shared: HashSet<String> = serde_json::from_value(basis["shared_runs"].clone())?;
        let mut assets = HashSet::new();
        for run in &shared {
            for item in self.run(run)?["request"]["attachments"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if let Some(id) = item["id"].as_str() {
                    assets.insert(id.to_owned());
                }
            }
        }
        let mut draft_keys = HashSet::new();
        for member in &family {
            let host = self.entity("thread", member)?.unwrap_or(Value::Null);
            let project = host["workspace_id"].as_str().unwrap_or("default");
            for value in [
                self.entity("kernel_thread", member)?.unwrap_or(Value::Null)["workspace"].clone(),
                self.entity("workflow_options", member)?
                    .unwrap_or(Value::Null)["workspace"]
                    .clone(),
                self.entity("project", project)?.unwrap_or(Value::Null)["path"].clone(),
            ] {
                if let Some(root) = value.as_str() {
                    for kind in ["composer", "editor"] {
                        draft_keys.insert(crate::types::sha(
                            json!([project, member, root, kind]).to_string().as_bytes(),
                        ));
                    }
                }
            }
        }
        let mut c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let entities: Vec<(String, String, Value)> = {
            let mut s = tx.prepare("SELECT kind,id,value FROM entities")?;
            s.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .map(|row| {
                let (k, id, v) = row?;
                Ok((k, id, serde_json::from_str(&v)?))
            })
            .collect::<Result<_>>()?
        };
        let owned_schedules: HashSet<_> = entities
            .iter()
            .filter(|(kind, _, v)| {
                kind == "schedule"
                    && v["target_thread_id"]
                        .as_str()
                        .is_some_and(|id| family.contains(id))
            })
            .map(|(_, id, _)| id.clone())
            .collect();
        let surviving_threads: HashSet<_> = entities
            .iter()
            .filter(|(kind, id, _)| kind == "thread" && !family.contains(id))
            .map(|(_, id, _)| id.clone())
            .collect();
        for (kind, id, mut value) in entities {
            if kind == "workflow_operation" {
                let endpoints = [&value["source_thread_id"], &value["target_thread_id"]];
                if endpoints
                    .iter()
                    .any(|v| v.as_str().is_some_and(|id| family.contains(id)))
                {
                    if endpoints
                        .iter()
                        .any(|v| v.as_str().is_some_and(|id| surviving_threads.contains(id)))
                    {
                        tx.execute(
                            "UPDATE entities SET value=? WHERE kind=? AND id=?",
                            params![workflow_receipt(&value).to_string(), kind, id],
                        )?;
                    } else {
                        tx.execute(
                            "DELETE FROM entities WHERE kind=? AND id=?",
                            params![kind, id],
                        )?;
                    }
                    continue;
                }
            }
            // An autonomous schedule creates a fresh chat per occurrence. Keep
            // that independent task, but erase its deleted last-chat pointer.
            if kind == "schedule"
                && !owned_schedules.contains(&id)
                && value["last_thread_id"]
                    .as_str()
                    .is_some_and(|id| family.contains(id))
            {
                for field in [
                    "last_thread_id",
                    "last_run_id",
                    "last_result",
                    "last_monitor_state",
                    "last_monitor_error",
                    "last_fingerprint",
                    "occurrence_id",
                ] {
                    value[field] = Value::Null;
                }
                value["last_status"] = json!("idle");
                value["revision"] = json!(value["revision"].as_u64().unwrap_or(0) + 1);
                tx.execute(
                    "UPDATE entities SET value=? WHERE kind=? AND id=?",
                    params![value.to_string(), kind, id],
                )?;
                continue;
            }
            let scoped = [
                &value["thread_id"],
                &value["thread"],
                &value["scope"]["thread_id"],
                &value["scope"]["threadId"],
            ]
            .iter()
            .any(|v| v.as_str().is_some_and(|id| family.contains(id)));
            let binding = family.contains(&id)
                && matches!(
                    kind.as_str(),
                    "thread"
                        | "kernel_thread"
                        | "kernel_session"
                        | "thread_history"
                        | "workflow_options"
                        | "workflow_lock"
                        | "thread_read_state"
                        | "imported_transcript"
                        | "local_memory_binding"
                        | "local_memory_preferences"
                        | "workflow_parent"
                        | "queue_control"
                        | "remote_handoff_lock"
                );
            let run_owned = value["run_id"]
                .as_str()
                .is_some_and(|id| purge.contains(id));
            let shared_evidence =
                !matches!(kind.as_str(), "kernel_agent" | "user_input" | "interaction")
                    && (assets.contains(&id)
                        || value["run_id"]
                            .as_str()
                            .is_some_and(|id| shared.contains(id)));
            let schedule_owned = kind == "schedule" && owned_schedules.contains(&id)
                || value["schedule_id"]
                    .as_str()
                    .is_some_and(|id| owned_schedules.contains(id));
            let run_binding = purge.contains(&id)
                && matches!(
                    kind.as_str(),
                    "run_delivery" | "run_capabilities" | "review_enabled" | "kernel_turn"
                );
            if kind != "thread_delete_operation"
                && ((scoped && !shared_evidence)
                    || binding
                    || schedule_owned
                    || run_binding
                    || run_owned
                    || kind == "draft" && draft_keys.contains(&id))
            {
                tx.execute(
                    "DELETE FROM entities WHERE kind=? AND id=?",
                    params![kind, id],
                )?;
            }
        }
        let raw: Option<String> = tx
            .query_row(
                "SELECT value FROM entities WHERE kind='sidebar' AND id='preferences'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(raw) = raw {
            let mut sidebar: Value = serde_json::from_str(&raw)?;
            for field in ["thread_sections", "thread_projects"] {
                if let Some(map) = sidebar[field].as_object_mut() {
                    for member in &family {
                        map.remove(member);
                    }
                }
            }
            for field in ["thread_order", "pinned_order"] {
                if let Some(values) = sidebar[field].as_array_mut() {
                    values.retain(|v| {
                        !v.as_str().is_some_and(|id| {
                            family.contains(id)
                                || id
                                    .strip_prefix("thread:")
                                    .is_some_and(|id| family.contains(id))
                        })
                    });
                }
            }
            sidebar["revision"] = json!(sidebar["revision"].as_u64().unwrap_or(0) + 1);
            tx.execute(
                "UPDATE entities SET value=? WHERE kind='sidebar' AND id='preferences'",
                [sidebar.to_string()],
            )?;
        }
        for id in &purge {
            tx.execute("DELETE FROM events WHERE run_id=?", [id])?;
            tx.execute("DELETE FROM calls WHERE run_id=?", [id])?;
            tx.execute("DELETE FROM messages WHERE run_id=?", [id])?;
            tx.execute("DELETE FROM runs WHERE id=?", [id])?;
        }
        for member in &family {
            tx.execute("INSERT INTO entities VALUES('deleted_thread',?,?) ON CONFLICT(kind,id) DO UPDATE SET value=excluded.value",params![member,json!({"id":member,"operation_id":operation,"deleted_at":now()}).to_string()])?;
        }
        tx.execute("INSERT INTO entities VALUES('thread_delete_operation',?,?) ON CONFLICT(kind,id) DO UPDATE SET value=excluded.value",params![operation,receipt.to_string()])?;
        tx.commit()?;
        Ok(())
    }
}
