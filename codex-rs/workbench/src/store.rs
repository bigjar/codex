use crate::types::{RunRequest, now};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};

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
        tx.execute("INSERT INTO runs(id,thread_id,request,status,created_at,updated_at,parent_id) VALUES(?,?,?,'running',?,?,?)", params![rid,request.thread_id,serde_json::to_string(request)?,time,time,parent]).context("同一会话已有运行，或运行记录无法写入")?;
        tx.execute(
            "INSERT INTO messages(thread_id,run_id,role,content,created_at) VALUES(?,?,'user',?,?)",
            params![request.thread_id, rid, request.prompt, time],
        )?;
        tx.commit()?;
        Ok(rid)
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
            let mut stmt = c.prepare("SELECT id FROM runs WHERE (?1 IS NULL OR thread_id=?1) ORDER BY rowid DESC LIMIT 100")?;
            stmt.query_map([thread], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        ids.iter().map(|id| self.run(id)).collect()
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
                "UPDATE runs SET status=? WHERE id=? AND status IN ('running','waiting')",
                params![if waiting { "waiting" } else { "running" }, rid],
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
