//! Read/write-separated SQLite connection pool for WAL-mode concurrent access.
//!
//! Writes serialize through a single read-write connection, while reads check out
//! from a fixed pool of read-only connections (`PRAGMA query_only = ON`) so
//! concurrent readers never block each other or wait on active writers.

use anyhow::Result;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{
        Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const READ_POOL_SIZE: usize = 4;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const SLOW_WRITE_THRESHOLD: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DbPoolMetrics {
    pub reader_pool_size: usize,
    pub read_ops: u64,
    pub write_ops: u64,
    pub slow_writes: u64,
}

struct ReaderPool {
    available: Mutex<Vec<Connection>>,
    ready: Condvar,
}

impl ReaderPool {
    fn open(path: &Path, size: usize) -> Result<Self> {
        let mut connections = Vec::with_capacity(size);
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_URI;
        for _ in 0..size {
            let conn = Connection::open_with_flags(path, flags)?;
            conn.busy_timeout(BUSY_TIMEOUT)?;
            conn.execute_batch("PRAGMA query_only=ON; PRAGMA temp_store=MEMORY;")?;
            connections.push(conn);
        }
        Ok(Self {
            available: Mutex::new(connections),
            ready: Condvar::new(),
        })
    }

    fn checkout(&self) -> Result<ReaderGuard<'_>> {
        let mut guard = self
            .available
            .lock()
            .map_err(|_| anyhow::anyhow!("数据库读连接池锁损坏"))?;
        loop {
            if let Some(conn) = guard.pop() {
                return Ok(ReaderGuard {
                    pool: self,
                    conn: Some(conn),
                });
            }
            guard = self
                .ready
                .wait(guard)
                .map_err(|_| anyhow::anyhow!("数据库读连接池等待锁损坏"))?;
        }
    }
}

struct ReaderGuard<'a> {
    pool: &'a ReaderPool,
    conn: Option<Connection>,
}

impl ReaderGuard<'_> {
    fn conn(&self) -> Result<&Connection> {
        self.conn
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("数据库读连接不可用"))
    }
}

impl Drop for ReaderGuard<'_> {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take()
            && let Ok(mut available) = self.pool.available.lock()
        {
            available.push(conn);
            self.pool.ready.notify_one();
        }
    }
}

pub(crate) struct DbPool {
    writer: Mutex<Connection>,
    readers: Option<ReaderPool>,
    read_ops: AtomicU64,
    write_ops: AtomicU64,
    slow_writes: AtomicU64,
}

impl DbPool {
    pub(crate) fn open(
        path: &Path,
        initialize_writer: impl FnOnce(&mut Connection) -> Result<()>,
    ) -> Result<Self> {
        let mut writer = Connection::open(path)?;
        #[cfg(unix)]
        if path.exists() {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        writer.busy_timeout(BUSY_TIMEOUT)?;
        writer.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA foreign_keys=ON;
             PRAGMA temp_store=MEMORY;",
        )?;
        initialize_writer(&mut writer)?;

        // File-backed databases open a dedicated WAL reader pool. In-memory
        // databases fall back to sharing the writer connection.
        let readers = if path.to_str() != Some(":memory:") && path.is_file() {
            Some(ReaderPool::open(path, READ_POOL_SIZE)?)
        } else {
            None
        };

        Ok(Self {
            writer: Mutex::new(writer),
            readers,
            read_ops: AtomicU64::new(0),
            write_ops: AtomicU64::new(0),
            slow_writes: AtomicU64::new(0),
        })
    }

    pub(crate) fn read<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T>,
    {
        self.read_ops.fetch_add(1, Ordering::Relaxed);
        if let Some(readers) = &self.readers {
            let guard = readers.checkout()?;
            f(guard.conn()?)
        } else {
            let guard = self
                .writer
                .lock()
                .map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
            f(&guard)
        }
    }

    pub(crate) fn write<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T>,
    {
        let started = Instant::now();
        self.write_ops.fetch_add(1, Ordering::Relaxed);
        let mut guard = self
            .writer
            .lock()
            .map_err(|_| anyhow::anyhow!("数据库锁损坏"))?;
        let out = f(&mut guard);
        let elapsed = started.elapsed();
        if elapsed >= SLOW_WRITE_THRESHOLD {
            self.slow_writes.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                elapsed_ms = elapsed.as_millis() as u64,
                "slow sqlite write transaction"
            );
        }
        out
    }

    pub(crate) fn metrics(&self) -> DbPoolMetrics {
        DbPoolMetrics {
            reader_pool_size: if self.readers.is_some() {
                READ_POOL_SIZE
            } else {
                0
            },
            read_ops: self.read_ops.load(Ordering::Relaxed),
            write_ops: self.write_ops.load(Ordering::Relaxed),
            slow_writes: self.slow_writes.load(Ordering::Relaxed),
        }
    }

    #[cfg(test)]
    pub(crate) fn reader_pool_size(&self) -> usize {
        self.readers
            .as_ref()
            .and_then(|pool| pool.available.lock().ok().map(|v| v.len()))
            .unwrap_or(0)
    }
}
