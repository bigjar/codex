mod migrations;
pub mod models;
mod pool;
mod thread_menu;

use anyhow::{Context, Result, ensure};
use codex_workbench_types::{RunRequest, now};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

pub use pool::DbPoolMetrics;

#[derive(Clone)]
pub struct Store {
    pool: Arc<pool::DbPool>,
}

impl Store {
    pub fn metrics(&self) -> DbPoolMetrics {
        self.pool.metrics()
    }

    pub fn open(path: &Path) -> Result<Self> {
        let pool = pool::DbPool::open(path, |connection| {
            migrations::apply(connection)?;
            connection.execute(
                "UPDATE runs SET status='interrupted' WHERE status IN ('running','waiting')",
                [],
            )?;
            Ok(())
        })?;
        Ok(Self {
            pool: Arc::new(pool),
        })
    }

    pub(crate) fn read<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T>,
    {
        self.pool.read(f)
    }

    pub(crate) fn write<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T>,
    {
        self.pool.write(f)
    }

    /// Execute a read-only database closure on Tokio's blocking thread pool so
    /// async handlers and streams never stall executor worker threads.
    pub async fn read_async<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let pool = self.pool.clone();
        tokio::task::spawn_blocking(move || pool.read(f))
            .await
            .map_err(|e| anyhow::anyhow!("数据库读任务中断：{e}"))?
    }

    /// Execute a write database closure on Tokio's blocking thread pool.
    pub async fn write_async<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let pool = self.pool.clone();
        tokio::task::spawn_blocking(move || pool.write(f))
            .await
            .map_err(|e| anyhow::anyhow!("数据库写任务中断：{e}"))?
    }

    pub async fn events_async(&self, rid: String, after: i64) -> Result<Vec<Value>> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || store.events(&rid, after))
            .await
            .map_err(|e| anyhow::anyhow!("数据库读任务中断：{e}"))?
    }

    pub async fn run_async(&self, rid: String) -> Result<Value> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || store.run(&rid))
            .await
            .map_err(|e| anyhow::anyhow!("数据库读任务中断：{e}"))?
    }

    pub fn schema_version(&self) -> Result<i64> {
        self.read(migrations::current_version)
    }

    pub fn entities(&self, kind: &str) -> Result<Vec<Value>> {
        self.read(|c| {
            let mut stmt = c.prepare("SELECT value FROM entities WHERE kind=? ORDER BY rowid")?;
            let rows = stmt.query_map([kind], |r| r.get::<_, String>(0))?;
            rows.map(|s| Ok(serde_json::from_str(&s?)?)).collect()
        })
    }

    pub fn has_any_entity(&self, kind: &str) -> Result<bool> {
        self.read(|c| {
            let exists: i64 = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM entities WHERE kind=? LIMIT 1)",
                [kind],
                |r| r.get(0),
            )?;
            Ok(exists != 0)
        })
    }

    /// Fetch only entities whose top-level JSON `field` matches one of `values`.
    /// Avoids deserializing completed historical entities during startup recovery.
    pub fn entities_with_field_in(
        &self,
        kind: &str,
        field: &str,
        values: &[&str],
    ) -> Result<Vec<Value>> {
        ensure!(
            !field.is_empty()
                && field
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "无效实体过滤字段"
        );
        if values.is_empty() {
            return Ok(Vec::new());
        }
        let json_path = format!("$.{field}");
        let placeholders = std::iter::repeat_n("?", values.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT value FROM entities WHERE kind=? AND json_extract(value, ?) IN ({placeholders}) ORDER BY rowid"
        );
        self.read(|c| {
            let mut stmt = c.prepare(&sql)?;
            let mut bind: Vec<&str> = Vec::with_capacity(values.len() + 2);
            bind.push(kind);
            bind.push(&json_path);
            bind.extend_from_slice(values);
            let rows = stmt.query_map(params_from_iter(bind), |r| r.get::<_, String>(0))?;
            rows.map(|s| Ok(serde_json::from_str(&s?)?)).collect()
        })
    }

    pub fn activity(&self) -> Result<Value> {
        self.read(|c| {
            let (runs, tokens, peak, longest) = c.query_row(
                "SELECT COUNT(*),COALESCE(SUM(COALESCE(json_extract(usage,'$.total_tokens'),0)),0),COALESCE(MAX(COALESCE(json_extract(usage,'$.total_tokens'),0)),0),COALESCE(MAX(MAX(0,(julianday(updated_at)-julianday(created_at))*86400000)),0) FROM runs",
                [],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, f64>(3)?,
                    ))
                },
            )?;
            let mut stmt = c.prepare(
                "SELECT substr(created_at,1,10),COUNT(*),COALESCE(SUM(COALESCE(json_extract(usage,'$.total_tokens'),0)),0) FROM runs GROUP BY substr(created_at,1,10) ORDER BY 1 DESC LIMIT 30",
            )?;
            let days = stmt
                .query_map([], |r| {
                    Ok(json!({
                        "day": r.get::<_, String>(0)?,
                        "runs": r.get::<_, i64>(1)?,
                        "tokens": r.get::<_, i64>(2)?
                    }))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!({
                "runs": runs,
                "tokens": tokens,
                "peak_tokens": peak,
                "longest_ms": longest,
                "days": days,
                "source": "local_recorded_usage",
                "includes_estimates": true
            }))
        })
    }

    pub fn entity(&self, kind: &str, id: &str) -> Result<Option<Value>> {
        self.read(|c| {
            let raw: Option<String> = c
                .query_row(
                    "SELECT value FROM entities WHERE kind=? AND id=?",
                    params![kind, id],
                    |r| r.get(0),
                )
                .optional()?;
            raw.map(|s| serde_json::from_str(&s).map_err(Into::into))
                .transpose()
        })
    }

    pub fn entity_typed<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>> {
        self.entity(kind, id)?
            .map(|value| serde_json::from_value(value).map_err(Into::into))
            .transpose()
    }

    pub fn entities_typed<T: DeserializeOwned>(&self, kind: &str) -> Result<Vec<T>> {
        self.entities(kind)?
            .into_iter()
            .map(|value| serde_json::from_value(value).map_err(Into::into))
            .collect()
    }

    /// Fetch multiple entities of the same `kind` in a single chunked SQL query.
    pub fn entities_by_ids(&self, kind: &str, ids: &[String]) -> Result<HashMap<String, Value>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        self.read(|c| {
            let mut result = HashMap::with_capacity(ids.len());
            for chunk in ids.chunks(400) {
                let placeholders = std::iter::repeat_n("?", chunk.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT id, value FROM entities WHERE kind = ? AND id IN ({placeholders})"
                );
                let mut stmt = c.prepare(&sql)?;
                let mut bind: Vec<&str> = Vec::with_capacity(chunk.len() + 1);
                bind.push(kind);
                bind.extend(chunk.iter().map(String::as_str));
                let rows = stmt.query_map(params_from_iter(bind), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (id, raw) = row?;
                    result.insert(id, serde_json::from_str(&raw)?);
                }
            }
            Ok(result)
        })
    }

    /// Fetch multiple runs by ID in a single chunked SQL query (eliminates N+1 lookups).
    pub fn runs_by_ids(&self, ids: &[String]) -> Result<HashMap<String, Value>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        self.read(|c| {
            let mut result = HashMap::with_capacity(ids.len());
            for chunk in ids.chunks(400) {
                let placeholders = std::iter::repeat_n("?", chunk.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT id,thread_id,request,status,created_at,updated_at,parent_id,result,usage,snapshot \
                     FROM runs WHERE id IN ({placeholders})"
                );
                let mut stmt = c.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(chunk.iter().map(String::as_str)), |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, String>(8)?,
                        r.get::<_, String>(9)?,
                    ))
                })?;
                for row in rows {
                    let raw = row?;
                    let id = raw.0.clone();
                    result.insert(
                        id,
                        json!({
                            "id": raw.0,
                            "thread_id": raw.1,
                            "request": serde_json::from_str::<Value>(&raw.2)?,
                            "status": raw.3,
                            "created_at": raw.4,
                            "updated_at": raw.5,
                            "parent_id": raw.6,
                            "result": raw.7,
                            "usage": serde_json::from_str::<Value>(&raw.8)?,
                            "runtime_snapshot": serde_json::from_str::<Value>(&raw.9)?
                        }),
                    );
                }
            }
            Ok(result)
        })
    }

    /// Fetch all persisted events for a set of runs in one ordered SQL query per chunk.
    pub fn events_by_run_ids(&self, ids: &[String]) -> Result<HashMap<String, Vec<Value>>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        self.read(|c| {
            let mut result: HashMap<String, Vec<Value>> = HashMap::with_capacity(ids.len());
            for chunk in ids.chunks(400) {
                let placeholders = std::iter::repeat_n("?", chunk.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT run_id, payload FROM events WHERE run_id IN ({placeholders}) ORDER BY run_id, seq"
                );
                let mut stmt = c.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(chunk.iter().map(String::as_str)), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (rid, raw) = row?;
                    result
                        .entry(rid)
                        .or_default()
                        .push(serde_json::from_str(&raw)?);
                }
            }
            Ok(result)
        })
    }

    pub fn put(&self, kind: &str, id: &str, value: Value) -> Result<()> {
        let encoded = serde_json::to_string(&value)?;
        self.write(|c| {
            c.execute(
                "INSERT INTO entities VALUES(?,?,?) ON CONFLICT(kind,id) DO UPDATE SET value=excluded.value",
                params![kind, id, encoded],
            )?;
            Ok(())
        })
    }

    pub fn insert_if_absent(&self, kind: &str, id: &str, value: &Value) -> Result<bool> {
        let encoded = value.to_string();
        self.write(|c| {
            Ok(c.execute(
                "INSERT INTO entities(kind,id,value) VALUES(?,?,?) ON CONFLICT(kind,id) DO NOTHING",
                params![kind, id, encoded],
            )? == 1)
        })
    }

    pub fn compare_and_put(
        &self,
        kind: &str,
        id: &str,
        expected: &Value,
        value: &Value,
    ) -> Result<bool> {
        let encoded = value.to_string();
        self.write(|c| {
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let current: Option<String> = tx
                .query_row(
                    "SELECT value FROM entities WHERE kind=? AND id=?",
                    params![kind, id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(current) = current else {
                return Ok(false);
            };
            let current_value: Value = serde_json::from_str(&current)?;
            if current_value != *expected {
                return Ok(false);
            }
            let updated = tx.execute(
                "UPDATE entities SET value=? WHERE kind=? AND id=?",
                params![encoded, kind, id],
            )?;
            tx.commit()?;
            Ok(updated == 1)
        })
    }

    pub fn delete(&self, kind: &str, id: &str) -> Result<bool> {
        self.write(|c| {
            Ok(c.execute(
                "DELETE FROM entities WHERE kind=? AND id=?",
                params![kind, id],
            )? != 0)
        })
    }

    pub fn create_run(&self, request: &RunRequest, parent: Option<&str>) -> Result<String> {
        self.create_run_idempotent(request, parent, None)
    }

    pub fn create_run_idempotent(
        &self,
        request: &RunRequest,
        parent: Option<&str>,
        fingerprint: Option<&str>,
    ) -> Result<String> {
        self.write(|c| {
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if let Some(parent) = parent {
                let latest: Option<String> = tx
                    .query_row(
                        "SELECT id FROM runs WHERE thread_id=? ORDER BY rowid DESC LIMIT 1",
                        [&request.thread_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let parent_thread: String =
                    tx.query_row("SELECT thread_id FROM runs WHERE id=?", [parent], |r| {
                        r.get(0)
                    })?;
                if parent_thread == request.thread_id {
                    ensure!(latest.as_deref() == Some(parent), "只允许恢复最新运行");
                }
            }
            let rid = codex_workbench_types::id("run");
            let time = now();
            for attachment in &request.attachments {
                let prior: Option<String> = tx
                    .query_row(
                        "SELECT value FROM entities WHERE kind='attachment_claim' AND id=?",
                        [&attachment.id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(prior) = prior {
                    ensure!(
                        serde_json::from_str::<Value>(&prior)?["thread_id"] == request.thread_id,
                        "附件已绑定其他聊天"
                    );
                } else {
                    tx.execute(
                        "INSERT INTO entities(kind,id,value) VALUES('attachment_claim',?,?)",
                        params![
                            attachment.id,
                            json!({"thread_id":request.thread_id}).to_string()
                        ],
                    )?;
                }
            }
            tx.execute(
                "INSERT INTO runs(id,thread_id,request,status,created_at,updated_at,parent_id) VALUES(?,?,?,'running',?,?,?)",
                params![
                    rid,
                    request.thread_id,
                    serde_json::to_string(request)?,
                    time,
                    time,
                    parent
                ],
            )
            .context("同一会话已有运行，或运行记录无法写入")?;
            tx.execute(
                "INSERT INTO messages(thread_id,run_id,role,content,created_at) VALUES(?,?,'user',?,?)",
                params![request.thread_id, rid, request.prompt, time],
            )?;
            if let (Some(key), Some(fingerprint)) = (&request.client_request_id, fingerprint) {
                let record =
                    json!({"fingerprint":fingerprint,"run_id":rid,"thread_id":request.thread_id});
                tx.execute(
                    "INSERT INTO entities(kind,id,value) VALUES('run_request',?,?)",
                    params![key, record.to_string()],
                )?;
            }
            tx.commit()?;
            Ok(rid)
        })
    }

    pub fn active_runs(&self) -> Result<Vec<Value>> {
        self.read(|c| {
            let mut statement = c.prepare(
                "SELECT id,thread_id,status FROM runs WHERE status IN ('running','waiting')",
            )?;
            Ok(statement
                .query_map([], |row| {
                    Ok(json!({
                        "id": row.get::<_, String>(0)?,
                        "thread_id": row.get::<_, String>(1)?,
                        "status": row.get::<_, String>(2)?
                    }))
                })?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn put_batch(&self, kind: &str, records: &[(String, Value)]) -> Result<()> {
        self.write(|c| {
            let tx = c.transaction()?;
            for (id, value) in records {
                tx.execute(
                    "INSERT INTO entities VALUES(?,?,?) ON CONFLICT(kind,id) DO UPDATE SET value=excluded.value",
                    params![kind, id, value.to_string()],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Publish related receipts only while the owning durable claim still matches.
    pub fn compare_and_put_entities(
        &self,
        kind: &str,
        id: &str,
        expected: &Value,
        records: &[(String, String, Value)],
    ) -> Result<bool> {
        self.write(|c| {
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let current: Option<String> = tx
                .query_row(
                    "SELECT value FROM entities WHERE kind=? AND id=?",
                    params![kind, id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(current) = current else {
                return Ok(false);
            };
            let current_value: Value = serde_json::from_str(&current)?;
            if current_value != *expected {
                return Ok(false);
            }
            for (kind, id, value) in records {
                tx.execute(
                    "INSERT INTO entities VALUES(?,?,?) ON CONFLICT(kind,id) DO UPDATE SET value=excluded.value",
                    params![kind, id, value.to_string()],
                )?;
            }
            tx.commit()?;
            Ok(true)
        })
    }

    /// Publish a workflow receipt and its product bindings in one commit.
    pub fn put_entities(&self, records: &[(String, String, Value)]) -> Result<()> {
        self.put_and_delete_entities(records, &[])
    }

    pub fn put_and_delete_entities(
        &self,
        records: &[(String, String, Value)],
        deletes: &[(String, String)],
    ) -> Result<()> {
        self.write(|c| {
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            for (kind, id, value) in records {
                tx.execute(
                    "INSERT INTO entities VALUES(?,?,?) ON CONFLICT(kind,id) DO UPDATE SET value=excluded.value",
                    params![kind, id, value.to_string()],
                )?;
            }
            for (kind, id) in deletes {
                tx.execute(
                    "DELETE FROM entities WHERE kind=? AND id=?",
                    params![kind, id],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn visible_run_ids(&self, thread: &str) -> Result<Vec<String>> {
        let own: Vec<String> = self.read(|c| {
            let mut stmt = c.prepare("SELECT id FROM runs WHERE thread_id=? ORDER BY rowid")?;
            Ok(stmt
                .query_map([thread], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?)
        })?;
        let Some(view) = self.entity("thread_history", thread)? else {
            return Ok(own);
        };
        let mut visible: Vec<String> = serde_json::from_value(view["prefix_runs"].clone())?;
        let offset = if let Some(after) = view["after_run_id"].as_str() {
            own.iter()
                .position(|id| id == after)
                .ok_or_else(|| anyhow::anyhow!("会话历史边界缺失"))?
                + 1
        } else {
            0
        };
        visible.extend(own.into_iter().skip(offset));
        let mut seen = std::collections::HashSet::new();
        ensure!(
            visible.iter().all(|id| seen.insert(id.clone())),
            "会话历史包含重复运行"
        );
        Ok(visible)
    }

    /// A view over original messages; never copy or erase source evidence.
    pub fn conversation_messages(&self, thread: &str) -> Result<Vec<Value>> {
        if self.entity("thread_history", thread)?.is_none() {
            return self.messages(thread);
        }
        let ids = self.visible_run_ids(thread)?;
        self.read(|c| {
            let mut stmt = c.prepare(
                "SELECT id,role,content,created_at,run_id FROM messages WHERE run_id=? ORDER BY id",
            )?;
            let mut messages = Vec::new();
            for id in ids {
                messages.extend(
                    stmt.query_map([id], |r| {
                        Ok(json!({
                            "id": r.get::<_, i64>(0)?,
                            "role": r.get::<_, String>(1)?,
                            "content": r.get::<_, String>(2)?,
                            "created_at": r.get::<_, String>(3)?,
                            "run_id": r.get::<_, String>(4)?
                        }))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?,
                );
            }
            Ok(messages)
        })
    }

    pub fn run(&self, rid: &str) -> Result<Value> {
        self.read(|c| {
            let raw = c.query_row(
                "SELECT id,thread_id,request,status,created_at,updated_at,parent_id,result,usage,snapshot FROM runs WHERE id=?",
                [rid],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, String>(8)?,
                        r.get::<_, String>(9)?,
                    ))
                },
            )?;
            Ok(json!({
                "id": raw.0,
                "thread_id": raw.1,
                "request": serde_json::from_str::<Value>(&raw.2)?,
                "status": raw.3,
                "created_at": raw.4,
                "updated_at": raw.5,
                "parent_id": raw.6,
                "result": raw.7,
                "usage": serde_json::from_str::<Value>(&raw.8)?,
                "runtime_snapshot": serde_json::from_str::<Value>(&raw.9)?
            }))
        })
    }

    pub fn runs(&self, thread: Option<&str>) -> Result<Vec<Value>> {
        self.read(|c| {
            let mut stmt = c.prepare(
                "SELECT id,thread_id,request,status,created_at,updated_at,parent_id,result,usage,snapshot \
                 FROM runs \
                 WHERE (?1 IS NULL OR thread_id=?1) \
                   AND (?1 IS NOT NULL OR NOT EXISTS(SELECT 1 FROM entities e WHERE e.kind='deleted_thread' AND e.id=runs.thread_id)) \
                 ORDER BY rowid DESC LIMIT 100",
            )?;
            let rows = stmt.query_map([thread], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, String>(9)?,
                ))
            })?;
            rows.map(|row| {
                let raw = row?;
                Ok(json!({
                    "id": raw.0,
                    "thread_id": raw.1,
                    "request": serde_json::from_str::<Value>(&raw.2)?,
                    "status": raw.3,
                    "created_at": raw.4,
                    "updated_at": raw.5,
                    "parent_id": raw.6,
                    "result": raw.7,
                    "usage": serde_json::from_str::<Value>(&raw.8)?,
                    "runtime_snapshot": serde_json::from_str::<Value>(&raw.9)?
                }))
            })
            .collect()
        })
    }

    pub fn thread_busy(&self, thread: &str) -> Result<bool> {
        self.read(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE thread_id=? AND status IN ('running','waiting'))",
                [thread],
                |r| r.get(0),
            )?)
        })
    }

    pub fn busy(&self) -> Result<bool> {
        self.read(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE status IN ('running','waiting'))",
                [],
                |r| r.get(0),
            )?)
        })
    }

    pub fn ancestor(&self, current: &str, source: &str) -> Result<bool> {
        let mut cursor = current.to_string();
        let mut seen = std::collections::HashSet::new();
        while seen.insert(cursor.clone()) && seen.len() <= 256 {
            if cursor == source {
                return Ok(true);
            }
            let run = self.run(&cursor)?;
            let Some(parent) = run["parent_id"].as_str() else {
                return Ok(false);
            };
            cursor = parent.into();
        }
        anyhow::bail!("恢复链无效")
    }

    pub fn waiting(&self, rid: &str, waiting: bool) -> Result<()> {
        self.write(|c| {
            c.execute(
                "UPDATE runs SET status=CASE WHEN ? OR EXISTS(SELECT 1 FROM entities WHERE kind='interaction' AND json_extract(value,'$.run_id')=? AND json_extract(value,'$.status') IN ('pending','responding')) THEN 'waiting' ELSE 'running' END WHERE id=? AND status IN ('running','waiting')",
                params![waiting, rid, rid],
            )?;
            Ok(())
        })
    }

    pub fn event(&self, rid: &str, mut value: Value) -> Result<Value> {
        self.write(|c| {
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let status: String =
                tx.query_row("SELECT status FROM runs WHERE id=?", [rid], |r| r.get(0))?;
            ensure!(
                matches!(status.as_str(), "running" | "waiting"),
                "运行已结束，不能追加事件"
            );
            let seq: i64 = tx.query_row(
                "SELECT COALESCE(MAX(seq),-1)+1 FROM events WHERE run_id=?",
                [rid],
                |r| r.get(0),
            )?;
            let created: String =
                tx.query_row("SELECT created_at FROM runs WHERE id=?", [rid], |r| {
                    r.get(0)
                })?;
            value["run_id"] = json!(rid);
            value["seq"] = json!(seq);
            value["at_ms"] = json!(
                (chrono::Utc::now()
                    - chrono::DateTime::parse_from_rfc3339(&created)?.with_timezone(&chrono::Utc))
                .num_milliseconds()
            );
            tx.execute(
                "INSERT INTO events VALUES(?,?,?)",
                params![rid, seq, serde_json::to_string(&value)?],
            )?;
            tx.commit()?;
            Ok(value)
        })
    }

    pub fn events(&self, rid: &str, after: i64) -> Result<Vec<Value>> {
        self.read(|c| {
            let mut stmt =
                c.prepare("SELECT payload FROM events WHERE run_id=? AND seq>? ORDER BY seq")?;
            stmt.query_map(params![rid, after], |r| r.get::<_, String>(0))?
                .map(|s| Ok(serde_json::from_str(&s?)?))
                .collect()
        })
    }

    /// Persist a batch of events for `rid` inside a single SQLite write transaction.
    pub fn append_events_batch(&self, rid: &str, batch: Vec<Value>) -> Result<Vec<Value>> {
        if batch.is_empty() {
            return Ok(Vec::new());
        }
        self.write(|c| {
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let start_seq: i64 = tx.query_row(
                "SELECT COALESCE(MAX(seq)+1,0) FROM events WHERE run_id=?",
                [rid],
                |r| r.get(0),
            )?;
            let created: String =
                tx.query_row("SELECT created_at FROM runs WHERE id=?", [rid], |r| {
                    r.get(0)
                })?;
            let created_dt =
                chrono::DateTime::parse_from_rfc3339(&created)?.with_timezone(&chrono::Utc);
            let now_ms = (chrono::Utc::now() - created_dt).num_milliseconds();
            let mut stmt = tx.prepare("INSERT INTO events VALUES(?,?,?)")?;
            let mut persisted = Vec::with_capacity(batch.len());
            for (next_seq, mut value) in (start_seq..).zip(batch) {
                value["run_id"] = json!(rid);
                value["seq"] = json!(next_seq);
                value["at_ms"] = json!(now_ms);
                stmt.execute(params![rid, next_seq, serde_json::to_string(&value)?])?;
                persisted.push(value);
            }
            drop(stmt);
            tx.commit()?;
            Ok(persisted)
        })
    }

    /// Indexed relational query over `projects` ordered by `updated_at DESC`.
    pub fn projects_indexed(&self, include_archived: bool) -> Result<Vec<models::ProjectRecord>> {
        self.read(|c| {
            let sql = if include_archived {
                "SELECT value FROM projects ORDER BY archived ASC, updated_at DESC, id ASC"
            } else {
                "SELECT value FROM projects WHERE archived = 0 ORDER BY updated_at DESC, id ASC"
            };
            let mut stmt = c.prepare(sql)?;
            stmt.query_map([], |r| r.get::<_, String>(0))?
                .map(|raw| Ok(serde_json::from_str(&raw?)?))
                .collect()
        })
    }

    /// Indexed relational query over `threads` scoped by `workspace_id`, ordered by `pinned DESC, updated_at DESC`.
    pub fn threads_by_workspace(
        &self,
        workspace_id: &str,
        include_archived: bool,
    ) -> Result<Vec<models::ThreadRecord>> {
        self.read(|c| {
            let sql = if include_archived {
                "SELECT value FROM threads WHERE workspace_id = ? ORDER BY pinned DESC, updated_at DESC, id ASC"
            } else {
                "SELECT value FROM threads WHERE workspace_id = ? AND archived = 0 ORDER BY pinned DESC, updated_at DESC, id ASC"
            };
            let mut stmt = c.prepare(sql)?;
            stmt.query_map([workspace_id], |r| r.get::<_, String>(0))?
                .map(|raw| Ok(serde_json::from_str(&raw?)?))
                .collect()
        })
    }

    /// Indexed relational query for enabled schedules due at or before `now_iso`.
    pub fn due_schedules(&self, now_iso: &str) -> Result<Vec<models::ScheduleRecord>> {
        self.read(|c| {
            let mut stmt = c.prepare(
                "SELECT value FROM schedules WHERE enabled = 1 AND next_run_at != '' AND next_run_at <= ? ORDER BY next_run_at ASC",
            )?;
            stmt.query_map([now_iso], |r| r.get::<_, String>(0))?
                .map(|raw| Ok(serde_json::from_str(&raw?)?))
                .collect()
        })
    }

    pub fn snapshot(&self, rid: &str, value: &Value) -> Result<()> {
        let encoded = serde_json::to_string(value)?;
        self.write(|c| {
            c.execute(
                "UPDATE runs SET snapshot=?,updated_at=? WHERE id=? AND status IN ('running','waiting')",
                params![encoded, now(), rid],
            )?;
            Ok(())
        })
    }

    pub fn usage(&self, rid: &str, value: &Value) -> Result<()> {
        let encoded = serde_json::to_string(value)?;
        self.write(|c| {
            c.execute("UPDATE runs SET usage=? WHERE id=?", params![encoded, rid])?;
            Ok(())
        })
    }

    pub fn finish(&self, rid: &str, status: &str, text: &str) -> Result<()> {
        self.write(|c| {
            let tx = c.transaction()?;
            let changed = tx.execute(
                "UPDATE runs SET status=?,result=?,updated_at=? WHERE id=? AND status IN ('running','waiting')",
                params![status, text, now(), rid],
            )?;
            if changed > 0 {
                tx.execute(
                    "INSERT OR IGNORE INTO messages(thread_id,run_id,role,content,created_at) SELECT thread_id,id,'assistant',?,? FROM runs WHERE id=?",
                    params![text, now(), rid],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn messages(&self, thread: &str) -> Result<Vec<Value>> {
        self.read(|c| {
            let mut s = c.prepare(
                "SELECT id,role,content,created_at,run_id FROM messages WHERE thread_id=? ORDER BY id",
            )?;
            Ok(s.query_map([thread], |r| {
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "role": r.get::<_, String>(1)?,
                    "content": r.get::<_, String>(2)?,
                    "created_at": r.get::<_, String>(3)?,
                    "run_id": r.get::<_, String>(4)?
                }))
            })?
            .collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn message_search_candidates(&self, query: &str) -> Result<(Vec<(String, String)>, bool)> {
        self.read(|c| {
            let mut stmt = c.prepare(
                "SELECT run_id,substr(content,max(1,instr(lower(content),lower(?1))-60),240) FROM messages WHERE instr(lower(content),lower(?1))>0 ORDER BY id DESC LIMIT 10001",
            )?;
            let mut values = stmt
                .query_map([query], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let truncated = values.len() > 10000;
            values.truncate(10000);
            Ok((values, truncated))
        })
    }

    pub fn call_start(
        &self,
        rid: &str,
        id: &str,
        name: &str,
        args: &Value,
        parent: Option<&str>,
    ) -> Result<()> {
        let encoded_args = args.to_string();
        self.write(|c| {
            c.execute(
                "INSERT INTO calls VALUES(?,?,?,?,'prepared',NULL,?)",
                params![rid, id, name, encoded_args, parent],
            )?;
            Ok(())
        })
    }

    pub fn call_phase(&self, rid: &str, id: &str, phase: &str) -> Result<()> {
        self.write(|c| {
            c.execute(
                "UPDATE calls SET phase=? WHERE run_id=? AND id=?",
                params![phase, rid, id],
            )?;
            Ok(())
        })
    }

    pub fn call_finish(&self, rid: &str, id: &str, result: &Value) -> Result<()> {
        let encoded = result.to_string();
        self.write(|c| {
            c.execute(
                "UPDATE calls SET phase='finished',result=? WHERE run_id=? AND id=?",
                params![encoded, rid, id],
            )?;
            Ok(())
        })
    }

    pub fn commit_call(&self, rid: &str, id: &str, result: &Value, snapshot: &Value) -> Result<()> {
        let encoded_result = result.to_string();
        let encoded_snapshot = snapshot.to_string();
        self.write(|c| {
            let tx = c.transaction()?;
            let previous: Option<String> = tx.query_row(
                "SELECT result FROM calls WHERE run_id=? AND id=?",
                params![rid, id],
                |r| r.get(0),
            )?;
            if let Some(previous) = previous {
                ensure!(
                    serde_json::from_str::<Value>(&previous)? == *result,
                    "不能覆盖已提交工具结果"
                );
                return Ok(());
            }
            tx.execute(
                "UPDATE calls SET phase='finished',result=? WHERE run_id=? AND id=?",
                params![encoded_result, rid, id],
            )?;
            tx.execute(
                "UPDATE runs SET snapshot=?,updated_at=? WHERE id=? AND status IN ('running','waiting')",
                params![encoded_snapshot, now(), rid],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn finalize(&self, rid: &str, status: &str, text: &str, mut event: Value) -> Result<Value> {
        self.write(|c| {
            let tx = c.transaction()?;
            let changed = tx.execute(
                "UPDATE runs SET status=?,result=?,updated_at=? WHERE id=? AND status IN ('running','waiting')",
                params![status, text, now(), rid],
            )?;
            ensure!(changed == 1, "运行已进入终态，不能覆盖");
            tx.execute(
                "INSERT OR IGNORE INTO messages(thread_id,run_id,role,content,created_at) SELECT thread_id,id,'assistant',?,? FROM runs WHERE id=?",
                params![text, now(), rid],
            )?;
            let mid: i64 = tx.query_row(
                "SELECT id FROM messages WHERE run_id=? AND role='assistant'",
                [rid],
                |r| r.get(0),
            )?;
            let seq: i64 = tx.query_row(
                "SELECT COALESCE(MAX(seq),-1)+1 FROM events WHERE run_id=?",
                [rid],
                |r| r.get(0),
            )?;
            event["kind"] = json!("run_complete");
            event["run_id"] = json!(rid);
            event["seq"] = json!(seq);
            event["message_id"] = json!(mid);
            event["status"] = json!(status);
            event["result"] = json!(text);
            let created: String =
                tx.query_row("SELECT created_at FROM runs WHERE id=?", [rid], |r| {
                    r.get(0)
                })?;
            let elapsed = (chrono::Utc::now()
                - chrono::DateTime::parse_from_rfc3339(&created)?.with_timezone(&chrono::Utc))
            .num_milliseconds()
            .max(0);
            event["at_ms"] = json!(elapsed);
            if event["elapsed_ms"].is_null() {
                event["elapsed_ms"] = json!(elapsed);
            }
            // Every terminal path, including failure/cancellation, ships the same
            // durable details to the live UI. Capture inside the final transaction.
            let events: Vec<Value> = {
                let mut statement =
                    tx.prepare("SELECT payload FROM events WHERE run_id=? ORDER BY seq")?;
                let rows = statement.query_map([rid], |row| row.get::<_, String>(0))?;
                rows.map(|row| Ok(serde_json::from_str(&row?)?))
                    .collect::<Result<_>>()?
            };
            event["run_trace"] = json!({"events":events,"notes":[],"tools":[],"outputs":[]});
            tx.execute(
                "INSERT INTO events VALUES(?,?,?)",
                params![rid, seq, event.to_string()],
            )?;
            tx.commit()?;
            Ok(event)
        })
    }

    /// Return explicit host checks in observed completion order, without pulling
    /// previews, command output or unrelated tool payloads into the review API.
    pub fn delivery_calls(&self, rid: &str) -> Result<Vec<Value>> {
        self.read(|c| {
            let mut stmt = c.prepare(
                "WITH finished AS (
                    SELECT json_extract(payload,'$.call_id') AS call_id, MAX(seq) AS seq,
                           json_extract(payload,'$.agent_id') AS agent
                    FROM events WHERE run_id=?1 AND json_extract(payload,'$.kind')='tool_result'
                    GROUP BY call_id
                 )
                 SELECT json_object('id',calls.id,'tool',name,'phase',phase,
                            'path',arguments->'$.path','check',arguments->'$.delivery_check',
                            'command',arguments->'$.command','background',arguments->'$.run_in_background',
                            'probe',arguments->'$.probe','ok',result->'$.ok',
                            'unknown',result->'$.outcome_unknown','approval',result->'$._approval_required',
                            'hook_error',result->'$.hook_error','error',substr(json_extract(result,'$.error'),1,480),
                            'exit_code',result->'$.result.commands[0].exit_code','versions',result->'$.verified_files',
                            'driver_digest',result->'$.verification_driver_digest')
                 FROM calls LEFT JOIN finished ON finished.call_id=calls.id
                 WHERE calls.run_id=?1 AND finished.agent IS NULL
                   AND name IN ('artifact_open','run_command') AND json_type(arguments,'$.delivery_check')='object'
                 ORDER BY finished.seq IS NULL, finished.seq, calls.rowid")?;
            let rows = stmt.query_map([rid], |r| r.get::<_,String>(0))?;
            rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
        })
    }

    /// Resolve only requested failure identities. Return bounded diagnostics, never
    /// the command, traceback body, stdout, or unrelated tool results.
    pub fn blocked_delivery_calls(&self, rid: &str, keys: &[&str]) -> Result<Vec<Value>> {
        ensure!(keys.len() <= 64, "操作摘要读取超限");
        self.read(|c| {
            let mut stmt = c.prepare(
                "WITH candidates AS (
                    SELECT rowid AS seq,id,name,phase,result,name || ':' || id AS call_key,
                        CASE WHEN NOT (name IN ('artifact_open','run_command') AND json_type(arguments,'$.delivery_check') IS NOT NULL)
                            THEN name || ':' || COALESCE(json_extract(arguments,'$.path'),json_extract(arguments,'$.command'),
                            json_extract(arguments,'$.target'),CASE WHEN name IN ('run_tests','run_diagnostics') THEN 'all' ELSE '' END)
                        WHEN name='run_command' THEN json_extract(result,'$.command_check_key') END AS effect_key
                    FROM calls WHERE run_id=?1 AND (phase='executing' OR json_extract(result,'$.ok')=0 OR json_extract(result,'$.outcome_unknown')=1)
                        AND NOT (name='run_command' AND COALESCE(json_extract(arguments,'$.probe'),0)=1
                            AND json_type(arguments,'$.delivery_check') IS NULL
                            AND COALESCE(json_extract(arguments,'$.run_in_background'),0)=0
                            AND COALESCE(json_extract(arguments,'$.sandbox_permissions'),'')!='require_escalated'
                            AND COALESCE(json_extract(result,'$._approval_required'),0)=0
                            AND COALESCE(json_extract(result,'$.outcome_unknown'),0)=0
                            AND COALESCE(json_extract(result,'$.result.commands[0].exit_code'),0)>0)
                 ), matched AS (
                    SELECT w.key AS slot,candidates.id,candidates.name,phase,result,MAX(seq)
                    FROM json_each(?2) w JOIN candidates ON w.value=call_key OR w.value=effect_key GROUP BY w.key
                 ), diagnostic AS (
                    SELECT *, (SELECT value FROM json_each(result,'$.result.commands')
                                WHERE json_extract(value,'$.exit_code') != 0 LIMIT 1) AS failed_command FROM matched
                 )
                 SELECT json_object('slot',slot,'id',id,'tool',name,'unknown',
                        (phase='executing' OR COALESCE(json_extract(result,'$.outcome_unknown'),0)=1),
                        'error',substr(json_extract(result,'$.error'),1,480),
                        'exit_code',json_extract(failed_command,'$.exit_code'),
                        'stderr_tail',substr(json_extract(failed_command,'$.stderr'),-640))
                 FROM diagnostic")?;
            let rows = stmt.query_map(params![rid,serde_json::to_string(keys)?], |r|r.get::<_,String>(0))?;
            rows.map(|row|Ok(serde_json::from_str(&row?)?)).collect()
        })
    }

    /// Bounded evidence for comparing foreground code checks. Calls with missing
    /// or delegated event history never supply completion/order attestation.
    pub fn code_closure_calls(&self, rid: &str) -> Result<Vec<Value>> {
        self.read(|c| {
            let mut stmt = c.prepare(
                "WITH observed AS (
                    SELECT json_extract(payload,'$.call_id') AS cid,
                        MIN(CASE WHEN json_extract(payload,'$.kind')='tool_call' THEN seq END) AS started,
                        MAX(CASE WHEN json_extract(payload,'$.kind')='tool_result' THEN seq END) AS ended,
                        MAX(json_extract(payload,'$.agent_id') IS NOT NULL) AS delegated
                    FROM events WHERE run_id=?1 AND json_extract(payload,'$.kind') IN ('tool_call','tool_result')
                    GROUP BY cid
                 )
                 SELECT id,name,phase,started,ended,delegated,
                    json_object('path',arguments->'$.path',
                        'command',CASE WHEN length(arguments->>'$.command')<=16000 THEN arguments->>'$.command' END,
                        'delivery_check',arguments->'$.delivery_check','probe',arguments->'$.probe',
                        'sandbox_permissions',arguments->'$.sandbox_permissions',
                        'run_in_background',arguments->'$.run_in_background'),
                    json_object('ok',result->'$.ok','outcome_unknown',result->'$.outcome_unknown',
                        '_approval_required',result->'$._approval_required','hook_error',result->'$.hook_error',
                        'verified_files',result->'$.verified_files','verification_driver_digest',result->'$.verification_driver_digest',
                        'result',json_object('edit_id',result->'$.result.edit_id','commands',
                        CASE WHEN json_array_length(result,'$.result.commands')=1 THEN json_array(json_object(
                            'exit_code',result->'$.result.commands[0].exit_code','stderr',
                            CASE WHEN length(result->>'$.result.commands[0].stderr')<=16000
                                 THEN result->>'$.result.commands[0].stderr' END)) END))
                 FROM calls LEFT JOIN observed ON cid=id WHERE run_id=?1
                 ORDER BY started IS NULL,started,calls.rowid LIMIT 513")?;
            let rows = stmt.query_map([rid], |r| {
                let mut args: Value = serde_json::from_str(&r.get::<_,String>(6)?).unwrap_or_default();
                if let Some(obj) = args.as_object_mut() {
                    obj.retain(|_,value| !value.is_null());
                }
                Ok(json!({"call_id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,
                    "phase":r.get::<_,String>(2)?,"start_seq":r.get::<_,Option<i64>>(3)?,
                    "end_seq":r.get::<_,Option<i64>>(4)?,"main":r.get::<_,Option<i64>>(5)? == Some(0),
                    "arguments":args,"result":serde_json::from_str::<Value>(&r.get::<_,String>(7)?).unwrap_or_default()}))
            })?;
            let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(if rows.len() <= 512 { rows } else { Vec::new() })
        })
    }

    pub fn calls(&self, rid: &str) -> Result<Vec<Value>> {
        self.read(|c| {
            let mut s = c.prepare(
                "SELECT id,name,arguments,phase,result,parent_id FROM calls WHERE run_id=? ORDER BY rowid",
            )?;
            Ok(s.query_map([rid], |r| {
                Ok(json!({
                    "call_id": r.get::<_, String>(0)?,
                    "name": r.get::<_, String>(1)?,
                    "arguments": serde_json::from_str::<Value>(&r.get::<_, String>(2)?).unwrap_or(Value::Null),
                    "phase": r.get::<_, String>(3)?,
                    "result": r.get::<_, Option<String>>(4)?.and_then(|v| serde_json::from_str::<Value>(&v).ok()),
                    "parent_call_id": r.get::<_, Option<String>>(5)?
                }))
            })?
            .collect::<rusqlite::Result<_>>()?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_terminal_status_includes_durable_details_and_elapsed_time() -> Result<()> {
        for status in ["completed", "failed", "cancelled", "paused"] {
            let temp = tempfile::tempdir()?;
            let store = Store::open(&temp.path().join("store.sqlite"))?;
            let request: RunRequest =
                serde_json::from_value(json!({"prompt":"fixture","thread_id":"details"}))?;
            let rid = store.create_run(&request, None)?;
            store.event(
                &rid,
                json!({"kind":"tool_call","tool":"browser_snapshot","call_id":"snapshot"}),
            )?;
            store.event(
                &rid,
                json!({"kind":"error","message":"provider disconnected"}),
            )?;
            let terminal =
                store.finalize(&rid, status, "fixture", json!({"thread_id":"details"}))?;
            assert_eq!(
                terminal["run_trace"]["events"].as_array().map(Vec::len),
                Some(2)
            );
            assert_eq!(
                terminal["run_trace"]["events"][0]["tool"],
                "browser_snapshot"
            );
            assert!(terminal["elapsed_ms"].is_u64());
            assert_eq!(store.events(&rid, -1)?.last(), Some(&terminal));
            assert!(
                store
                    .finalize(&rid, "completed", "overwrite", json!({}))
                    .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn exclusive_run_and_durable_events() -> Result<()> {
        let d = tempfile::tempdir()?;
        let s = Store::open(&d.path().join("test.sqlite"))?;
        let request: RunRequest = serde_json::from_value(json!({"prompt":"test","thread_id":"t"}))?;
        let rid = s.create_run(&request, None)?;
        assert!(s.create_run(&request, None).is_err());
        assert_eq!(s.event(&rid, json!({"kind":"status"}))?["seq"], 0);
        assert_eq!(s.event(&rid, json!({"kind":"status"}))?["seq"], 1);
        assert_eq!(s.events(&rid, 0)?.len(), 1);
        s.finish(&rid, "completed", "done")?;
        s.finish(&rid, "failed", "late")?;
        assert_eq!(s.run(&rid)?["status"], "completed");
        assert_eq!(s.messages("t")?.len(), 2);
        Ok(())
    }

    #[test]
    fn wal_reader_pool_and_migrations_apply_cleanly() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("workbench.sqlite");
        let store = Store::open(&db)?;
        assert_eq!(store.schema_version()?, migrations::LATEST_SCHEMA_VERSION);
        assert_eq!(store.pool.reader_pool_size(), 4);

        // Re-opening an already migrated DB is idempotent.
        drop(store);
        let reopened = Store::open(&db)?;
        assert_eq!(
            reopened.schema_version()?,
            migrations::LATEST_SCHEMA_VERSION
        );
        Ok(())
    }

    #[test]
    fn compare_and_put_uses_structural_json_equality() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(&dir.path().join("cas.sqlite"))?;
        store.put("demo", "k1", json!({"a": 1, "b": 2}))?;
        // Different key insertion order in serde_json Value still compares equal.
        let expected: Value = serde_json::from_str(r#"{"b":2,"a":1}"#)?;
        assert!(store.compare_and_put("demo", "k1", &expected, &json!({"a": 3}))?);
        assert_eq!(store.entity("demo", "k1")?, Some(json!({"a": 3})));
        Ok(())
    }

    #[test]
    fn batch_queries_and_typed_models_preserve_data() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(&dir.path().join("batch.sqlite"))?;
        store.put(
            "thread",
            "t1",
            json!({"id":"t1","title":"Demo","workspace_id":"default","custom_flag":true}),
        )?;
        let typed: models::ThreadRecord = store.entity_typed("thread", "t1")?.unwrap();
        assert_eq!(typed.title, "Demo");
        assert_eq!(typed.extra.get("custom_flag"), Some(&json!(true)));

        let r1 = store.create_run(
            &serde_json::from_value(json!({"prompt":"p1","thread_id":"t1"}))?,
            None,
        )?;
        store.event(&r1, json!({"kind":"status","text":"a"}))?;
        store.finish(&r1, "completed", "ok1")?;
        let r2 = store.create_run(
            &serde_json::from_value(json!({"prompt":"p2","thread_id":"t1"}))?,
            None,
        )?;
        store.event(&r2, json!({"kind":"status","text":"b"}))?;
        store.put("run_delivery", &r1, json!({"files":[]}))?;

        let ids = vec![r1.clone(), r2.clone()];
        let runs = store.runs_by_ids(&ids)?;
        assert_eq!(runs.len(), 2);
        let deliveries = store.entities_by_ids("run_delivery", &ids)?;
        assert_eq!(deliveries.len(), 1);
        assert!(deliveries.contains_key(&r1));
        let events = store.events_by_run_ids(&ids)?;
        assert_eq!(events.get(&r1).map(Vec::len), Some(1));
        assert_eq!(events.get(&r2).map(Vec::len), Some(1));
        Ok(())
    }

    #[test]
    fn v3_relational_tables_stay_synced_with_entities_and_support_batch_events() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(&dir.path().join("relational.sqlite"))?;

        store.put(
            "project",
            "p1",
            json!({"id":"p1","name":"Alpha","path":"/tmp/a","archived":false,"updated_at":"2026-01-02T00:00:00Z"}),
        )?;
        store.put(
            "project",
            "p2",
            json!({"id":"p2","name":"Old","path":"/tmp/b","archived":true,"updated_at":"2026-01-03T00:00:00Z"}),
        )?;
        assert_eq!(store.projects_indexed(false)?.len(), 1);
        assert_eq!(store.projects_indexed(true)?.len(), 2);

        store.put(
            "thread",
            "t1",
            json!({"id":"t1","title":"Older","workspace_id":"p1","pinned":false,"archived":false,"updated_at":"2026-01-01T00:00:00Z"}),
        )?;
        store.put(
            "thread",
            "t2",
            json!({"id":"t2","title":"Pinned","workspace_id":"p1","pinned":true,"archived":false,"updated_at":"2026-01-01T00:00:00Z"}),
        )?;
        let ws_threads = store.threads_by_workspace("p1", false)?;
        assert_eq!(ws_threads.len(), 2);
        assert_eq!(ws_threads[0].id, "t2");

        store.delete("thread", "t2")?;
        assert_eq!(store.threads_by_workspace("p1", true)?.len(), 1);

        store.put(
            "schedule",
            "s1",
            json!({"id":"s1","thread_id":"t1","workspace_id":"p1","enabled":true,"next_run_at":"2026-01-01T01:00:00Z"}),
        )?;
        // Updating an existing schedule via UPSERT (`Store::put`) must trigger ON CONFLICT DO UPDATE cleanly.
        store.put(
            "schedule",
            "s1",
            json!({"id":"s1","thread_id":"t1","workspace_id":"p1","enabled":true,"next_run_at":"2026-01-01T01:30:00Z"}),
        )?;
        store.put(
            "schedule",
            "s2",
            json!({"id":"s2","thread_id":"t1","workspace_id":"p1","enabled":false,"next_run_at":"2026-01-01T01:00:00Z"}),
        )?;
        let due = store.due_schedules("2026-01-01T02:00:00Z")?;
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].id, "s1");

        let rid = store.create_run(
            &serde_json::from_value(json!({"prompt":"batch","thread_id":"t1"}))?,
            None,
        )?;
        let batch = store.append_events_batch(
            &rid,
            vec![
                json!({"kind":"delta","text":"a"}),
                json!({"kind":"delta","text":"b"}),
                json!({"kind":"delta","text":"c"}),
            ],
        )?;
        assert_eq!(batch.len(), 3);
        assert_eq!(batch[0]["seq"], 0);
        assert_eq!(batch[2]["seq"], 2);
        assert_eq!(store.events(&rid, -1)?.len(), 3);
        Ok(())
    }
}
