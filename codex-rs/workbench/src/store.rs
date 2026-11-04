use crate::types::{RunRequest, now};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};
#[cfg(feature = "app-server")]
mod thread_menu;

#[derive(Clone)]
pub struct Store(Arc<Mutex<Connection>>);
impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let connection = Connection::open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        connection.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;
            CREATE TABLE IF NOT EXISTS entities(kind TEXT NOT NULL,id TEXT NOT NULL,value TEXT NOT NULL,PRIMARY KEY(kind,id));
            CREATE TABLE IF NOT EXISTS runs(id TEXT PRIMARY KEY,thread_id TEXT NOT NULL,request TEXT NOT NULL,status TEXT NOT NULL,created_at TEXT NOT NULL,updated_at TEXT NOT NULL,parent_id TEXT,result TEXT,usage TEXT NOT NULL DEFAULT '{}',snapshot TEXT NOT NULL DEFAULT '{}');
            CREATE UNIQUE INDEX IF NOT EXISTS one_active_thread ON runs(thread_id) WHERE status IN ('running','waiting');
            CREATE TABLE IF NOT EXISTS events(run_id TEXT NOT NULL REFERENCES runs(id),seq INTEGER NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(run_id,seq));
            CREATE TABLE IF NOT EXISTS calls(run_id TEXT NOT NULL REFERENCES runs(id),id TEXT NOT NULL,name TEXT NOT NULL,arguments TEXT NOT NULL,phase TEXT NOT NULL,result TEXT,parent_id TEXT,PRIMARY KEY(run_id,id));
            CREATE TABLE IF NOT EXISTS messages(id INTEGER PRIMARY KEY,thread_id TEXT NOT NULL,run_id TEXT NOT NULL,role TEXT NOT NULL,content TEXT NOT NULL,created_at TEXT NOT NULL,UNIQUE(run_id,role));")?;
        connection.execute(
            "UPDATE runs SET status='interrupted' WHERE status IN ('running','waiting')",
            [],
        )?;
        Ok(Self(Arc::new(Mutex::new(connection))))
    }
    pub fn entities(&self, kind: &str) -> Result<Vec<Value>> {
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let mut stmt = c.prepare("SELECT value FROM entities WHERE kind=? ORDER BY rowid")?;
        let rows = stmt.query_map([kind], |r| r.get::<_, String>(0))?;
        rows.map(|s| Ok(serde_json::from_str(&s?)?)).collect()
    }
    pub fn activity(&self) -> Result<Value> {
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let (runs,tokens,peak,longest)=c.query_row("SELECT COUNT(*),COALESCE(SUM(COALESCE(json_extract(usage,'$.total_tokens'),0)),0),COALESCE(MAX(COALESCE(json_extract(usage,'$.total_tokens'),0)),0),COALESCE(MAX(MAX(0,(julianday(updated_at)-julianday(created_at))*86400000)),0) FROM runs",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,f64>(3)?)))?;
        let mut stmt=c.prepare("SELECT substr(created_at,1,10),COUNT(*),COALESCE(SUM(COALESCE(json_extract(usage,'$.total_tokens'),0)),0) FROM runs GROUP BY substr(created_at,1,10) ORDER BY 1 DESC LIMIT 30")?;
        let days=stmt.query_map([],|r|Ok(json!({"day":r.get::<_,String>(0)?,"runs":r.get::<_,i64>(1)?,"tokens":r.get::<_,i64>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(
            json!({"runs":runs,"tokens":tokens,"peak_tokens":peak,"longest_ms":longest,"days":days,"source":"local_recorded_usage","includes_estimates":true}),
        )
    }
    pub fn entity(&self, kind: &str, id: &str) -> Result<Option<Value>> {
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let raw: Option<String> = c
            .query_row(
                "SELECT value FROM entities WHERE kind=? AND id=?",
                params![kind, id],
                |r| r.get(0),
            )
            .optional()?;
        raw.map(|s| serde_json::from_str(&s).map_err(Into::into))
            .transpose()
    }
    pub fn put(&self, kind: &str, id: &str, value: Value) -> Result<()> {
        self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?.execute("INSERT INTO entities VALUES(?,?,?) ON CONFLICT(kind,id) DO UPDATE SET value=excluded.value", params![kind,id,serde_json::to_string(&value)?])?;
        Ok(())
    }
    pub fn insert_if_absent(&self, kind: &str, id: &str, value: &Value) -> Result<bool> {
        Ok(self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("数据库锁损坏"))?
            .execute(
                "INSERT INTO entities(kind,id,value) VALUES(?,?,?) ON CONFLICT(kind,id) DO NOTHING",
                params![kind, id, value.to_string()],
            )?
            == 1)
    }
    pub fn compare_and_put(
        &self,
        kind: &str,
        id: &str,
        expected: &Value,
        value: &Value,
    ) -> Result<bool> {
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        Ok(c.execute(
            "UPDATE entities SET value=? WHERE kind=? AND id=? AND value=?",
            params![value.to_string(), kind, id, expected.to_string()],
        )? == 1)
    }
    pub fn delete(&self, kind: &str, id: &str) -> Result<bool> {
        Ok(self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("数据库锁损坏"))?
            .execute(
                "DELETE FROM entities WHERE kind=? AND id=?",
                params![kind, id],
            )?
            != 0)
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
        let mut c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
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
        let rid = crate::types::id("run");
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
        tx.execute("INSERT INTO runs(id,thread_id,request,status,created_at,updated_at,parent_id) VALUES(?,?,?,'running',?,?,?)", params![rid,request.thread_id,serde_json::to_string(request)?,time,time,parent]).context("同一会话已有运行，或运行记录无法写入")?;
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
    }
    pub fn active_runs(&self) -> Result<Vec<Value>> {
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let mut statement = c.prepare(
            "SELECT id,thread_id,status FROM runs WHERE status IN ('running','waiting')",
        )?;
        Ok(statement.query_map([],|row|Ok(json!({"id":row.get::<_,String>(0)?,"thread_id":row.get::<_,String>(1)?,"status":row.get::<_,String>(2)?})))?.collect::<rusqlite::Result<_>>()?)
    }
    pub fn put_batch(&self, kind: &str, records: &[(String, Value)]) -> Result<()> {
        let mut c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let tx = c.transaction()?;
        for (id, value) in records {
            tx.execute("INSERT INTO entities VALUES(?,?,?) ON CONFLICT(kind,id) DO UPDATE SET value=excluded.value",params![kind,id,value.to_string()])?;
        }
        tx.commit()?;
        Ok(())
    }
    /// Publish related receipts only while the owning durable claim still matches.
    pub fn compare_and_put_entities(
        &self,
        kind: &str,
        id: &str,
        expected: &Value,
        records: &[(String, String, Value)],
    ) -> Result<bool> {
        let mut c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let current: Option<String> = tx
            .query_row(
                "SELECT value FROM entities WHERE kind=? AND id=?",
                params![kind, id],
                |r| r.get(0),
            )
            .optional()?;
        if current.as_deref() != Some(expected.to_string().as_str()) {
            return Ok(false);
        }
        for (kind, id, value) in records {
            tx.execute("INSERT INTO entities VALUES(?,?,?) ON CONFLICT(kind,id) DO UPDATE SET value=excluded.value",params![kind,id,value.to_string()])?;
        }
        tx.commit()?;
        Ok(true)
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
        let mut c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for (kind, id, value) in records {
            tx.execute("INSERT INTO entities VALUES(?,?,?) ON CONFLICT(kind,id) DO UPDATE SET value=excluded.value", params![kind,id,value.to_string()])?;
        }
        for (kind, id) in deletes {
            tx.execute(
                "DELETE FROM entities WHERE kind=? AND id=?",
                params![kind, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn visible_run_ids(&self, thread: &str) -> Result<Vec<String>> {
        let own: Vec<String> = {
            let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
            let mut stmt = c.prepare("SELECT id FROM runs WHERE thread_id=? ORDER BY rowid")?;
            stmt.query_map([thread], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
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
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let mut stmt = c.prepare(
            "SELECT id,role,content,created_at,run_id FROM messages WHERE run_id=? ORDER BY id",
        )?;
        let mut messages = Vec::new();
        for id in ids {
            messages.extend(stmt.query_map([id], |r| Ok(json!({"id":r.get::<_,i64>(0)?,"role":r.get::<_,String>(1)?,"content":r.get::<_,String>(2)?,"created_at":r.get::<_,String>(3)?,"run_id":r.get::<_,String>(4)?})))?.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        Ok(messages)
    }
    pub fn run(&self, rid: &str) -> Result<Value> {
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let raw = c.query_row("SELECT id,thread_id,request,status,created_at,updated_at,parent_id,result,usage,snapshot FROM runs WHERE id=?", [rid], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,Option<String>>(6)?,r.get::<_,Option<String>>(7)?,r.get::<_,String>(8)?,r.get::<_,String>(9)?)))?;
        Ok(
            json!({"id":raw.0,"thread_id":raw.1,"request":serde_json::from_str::<Value>(&raw.2)?,"status":raw.3,"created_at":raw.4,"updated_at":raw.5,"parent_id":raw.6,"result":raw.7,"usage":serde_json::from_str::<Value>(&raw.8)?,"runtime_snapshot":serde_json::from_str::<Value>(&raw.9)?}),
        )
    }
    pub fn runs(&self, thread: Option<&str>) -> Result<Vec<Value>> {
        let ids: Vec<String> = {
            let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
            let mut stmt = c.prepare("SELECT id FROM runs WHERE (?1 IS NULL OR thread_id=?1) AND (?1 IS NOT NULL OR NOT EXISTS(SELECT 1 FROM entities e WHERE e.kind='deleted_thread' AND e.id=runs.thread_id)) ORDER BY rowid DESC LIMIT 100")?;
            stmt.query_map([thread], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        ids.iter().map(|id| self.run(id)).collect()
    }
    pub fn thread_busy(&self, thread: &str) -> Result<bool> {
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM runs WHERE thread_id=? AND status IN ('running','waiting'))",[thread],|r|r.get(0))?)
    }
    pub fn busy(&self) -> Result<bool> {
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs WHERE status IN ('running','waiting'))",
            [],
            |r| r.get(0),
        )?)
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
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("数据库锁损坏"))?
            .execute(
                "UPDATE runs SET status=CASE WHEN ? OR EXISTS(SELECT 1 FROM entities WHERE kind='interaction' AND json_extract(value,'$.run_id')=? AND json_extract(value,'$.status') IN ('pending','responding')) THEN 'waiting' ELSE 'running' END WHERE id=? AND status IN ('running','waiting')",
                params![waiting,rid,rid],
            )?;
        Ok(())
    }
    pub fn event(&self, rid: &str, mut value: Value) -> Result<Value> {
        let mut c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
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
    }
    pub fn events(&self, rid: &str, after: i64) -> Result<Vec<Value>> {
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let mut stmt =
            c.prepare("SELECT payload FROM events WHERE run_id=? AND seq>? ORDER BY seq")?;
        stmt.query_map(params![rid, after], |r| r.get::<_, String>(0))?
            .map(|s| Ok(serde_json::from_str(&s?)?))
            .collect()
    }
    pub fn snapshot(&self, rid: &str, value: &Value) -> Result<()> {
        self.0.lock().map_err(|_|anyhow::anyhow!("数据库锁损坏坏"))?.execute("UPDATE runs SET snapshot=?,updated_at=? WHERE id=? AND status IN ('running','waiting')",params![serde_json::to_string(value)?,now(),rid])?;
        Ok(())
    }
    pub fn usage(&self, rid: &str, value: &Value) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("数据库锁损坏"))?
            .execute(
                "UPDATE runs SET usage=? WHERE id=?",
                params![serde_json::to_string(value)?, rid],
            )?;
        Ok(())
    }
    pub fn finish(&self, rid: &str, status: &str, text: &str) -> Result<()> {
        let mut c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let tx = c.transaction()?;
        let changed=tx.execute("UPDATE runs SET status=?,result=?,updated_at=? WHERE id=? AND status IN ('running','waiting')",params![status,text,now(),rid])?;
        if changed > 0 {
            tx.execute("INSERT OR IGNORE INTO messages(thread_id,run_id,role,content,created_at) SELECT thread_id,id,'assistant',?,? FROM runs WHERE id=?",params![text,now(),rid])?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn messages(&self, thread: &str) -> Result<Vec<Value>> {
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let mut s = c.prepare(
            "SELECT id,role,content,created_at,run_id FROM messages WHERE thread_id=? ORDER BY id",
        )?;
        Ok(s.query_map([thread],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"role":r.get::<_,String>(1)?,"content":r.get::<_,String>(2)?,"created_at":r.get::<_,String>(3)?,"run_id":r.get::<_,String>(4)?})))?.collect::<rusqlite::Result<_>>()?)
    }
    pub fn message_search_candidates(&self, query: &str) -> Result<(Vec<(String, String)>, bool)> {
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let mut stmt = c.prepare("SELECT run_id,substr(content,max(1,instr(lower(content),lower(?1))-60),240) FROM messages WHERE instr(lower(content),lower(?1))>0 ORDER BY id DESC LIMIT 10001")?;
        let mut values = stmt
            .query_map([query], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let truncated = values.len() > 10000;
        values.truncate(10000);
        Ok((values, truncated))
    }
    pub fn call_start(
        &self,
        rid: &str,
        id: &str,
        name: &str,
        args: &Value,
        parent: Option<&str>,
    ) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("数据库锁损坏"))?
            .execute(
                "INSERT INTO calls VALUES(?,?,?,?,'prepared',NULL,?)",
                params![rid, id, name, args.to_string(), parent],
            )?;
        Ok(())
    }
    pub fn call_phase(&self, rid: &str, id: &str, phase: &str) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("数据库锁损坏"))?
            .execute(
                "UPDATE calls SET phase=? WHERE run_id=? AND id=?",
                params![phase, rid, id],
            )?;
        Ok(())
    }
    pub fn call_finish(&self, rid: &str, id: &str, result: &Value) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("数据库锁损坏"))?
            .execute(
                "UPDATE calls SET phase='finished',result=? WHERE run_id=? AND id=?",
                params![result.to_string(), rid, id],
            )?;
        Ok(())
    }
    pub fn commit_call(&self, rid: &str, id: &str, result: &Value, snapshot: &Value) -> Result<()> {
        let mut c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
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
            params![result.to_string(), rid, id],
        )?;
        tx.execute("UPDATE runs SET snapshot=?,updated_at=? WHERE id=? AND status IN ('running','waiting')",params![snapshot.to_string(),now(),rid])?;
        tx.commit()?;
        Ok(())
    }
    pub fn finalize(&self, rid: &str, status: &str, text: &str, mut event: Value) -> Result<Value> {
        let mut c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let tx = c.transaction()?;
        let changed=tx.execute("UPDATE runs SET status=?,result=?,updated_at=? WHERE id=? AND status IN ('running','waiting')",params![status,text,now(),rid])?;
        ensure!(changed == 1, "运行已进入终态，不能覆盖");
        tx.execute("INSERT OR IGNORE INTO messages(thread_id,run_id,role,content,created_at) SELECT thread_id,id,'assistant',?,? FROM runs WHERE id=?",params![text,now(),rid])?;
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
    }
    pub fn calls(&self, rid: &str) -> Result<Vec<Value>> {
        let c = self.0.lock().map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let mut s=c.prepare("SELECT id,name,arguments,phase,result,parent_id FROM calls WHERE run_id=? ORDER BY rowid")?;
        Ok(s.query_map([rid],|r|Ok(json!({"call_id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"arguments":serde_json::from_str::<Value>(&r.get::<_,String>(2)?).unwrap_or(Value::Null),"phase":r.get::<_,String>(3)?,"result":r.get::<_,Option<String>>(4)?.and_then(|v|serde_json::from_str::<Value>(&v).ok()),"parent_call_id":r.get::<_,Option<String>>(5)?})))?.collect::<rusqlite::Result<_>>()?)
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
}
