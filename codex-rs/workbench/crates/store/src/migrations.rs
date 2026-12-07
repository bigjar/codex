//! Versioned SQLite schema migrations for the workbench store.
//!
//! Migrations are strictly additive/idempotent so existing `workbench.sqlite`
//! databases created before version tracking upgrade cleanly in place.

use anyhow::Result;
use codex_workbench_types::now;
use rusqlite::{Connection, params};

struct Migration {
    version: i64,
    name: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "baseline_core_tables",
        sql: "
            CREATE TABLE IF NOT EXISTS entities(
                kind TEXT NOT NULL,
                id TEXT NOT NULL,
                value TEXT NOT NULL,
                PRIMARY KEY(kind, id)
            );
            CREATE TABLE IF NOT EXISTS runs(
                id TEXT PRIMARY KEY,
                thread_id TEXT NOT NULL,
                request TEXT NOT NULL,
                status TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                parent_id TEXT,
                result TEXT,
                usage TEXT NOT NULL DEFAULT '{}',
                snapshot TEXT NOT NULL DEFAULT '{}'
            );
            CREATE UNIQUE INDEX IF NOT EXISTS one_active_thread
                ON runs(thread_id)
                WHERE status IN ('running', 'waiting');
            CREATE TABLE IF NOT EXISTS events(
                run_id TEXT NOT NULL REFERENCES runs(id),
                seq INTEGER NOT NULL,
                payload TEXT NOT NULL,
                PRIMARY KEY(run_id, seq)
            );
            CREATE TABLE IF NOT EXISTS calls(
                run_id TEXT NOT NULL REFERENCES runs(id),
                id TEXT NOT NULL,
                name TEXT NOT NULL,
                arguments TEXT NOT NULL,
                phase TEXT NOT NULL,
                result TEXT,
                parent_id TEXT,
                PRIMARY KEY(run_id, id)
            );
            CREATE TABLE IF NOT EXISTS messages(
                id INTEGER PRIMARY KEY,
                thread_id TEXT NOT NULL,
                run_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                created_at TEXT NOT NULL,
                UNIQUE(run_id, role)
            );
        ",
    },
    Migration {
        version: 2,
        name: "hot_path_indexes",
        sql: "
            CREATE INDEX IF NOT EXISTS idx_runs_thread_status
                ON runs(thread_id, status);
            CREATE INDEX IF NOT EXISTS idx_runs_status
                ON runs(status);
            CREATE INDEX IF NOT EXISTS idx_messages_thread_id
                ON messages(thread_id, id);
            CREATE INDEX IF NOT EXISTS idx_calls_run_id
                ON calls(run_id);
            CREATE INDEX IF NOT EXISTS idx_entities_interaction_run
                ON entities(kind, json_extract(value, '$.run_id'))
                WHERE kind = 'interaction';
        ",
    },
    Migration {
        version: 3,
        name: "hot_entities_relational_tables",
        sql: "
            CREATE TABLE IF NOT EXISTS projects(
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL DEFAULT '',
                path TEXT NOT NULL DEFAULT '',
                archived INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL DEFAULT '',
                value TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_projects_archived_updated
                ON projects(archived, updated_at DESC);

            CREATE TABLE IF NOT EXISTS threads(
                id TEXT PRIMARY KEY,
                workspace_id TEXT NOT NULL DEFAULT 'default',
                title TEXT NOT NULL DEFAULT '',
                pinned INTEGER NOT NULL DEFAULT 0,
                archived INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL DEFAULT '',
                value TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_threads_workspace_archived_updated
                ON threads(workspace_id, archived, updated_at DESC);

            CREATE TABLE IF NOT EXISTS schedules(
                id TEXT PRIMARY KEY,
                thread_id TEXT NOT NULL DEFAULT '',
                workspace_id TEXT NOT NULL DEFAULT 'default',
                enabled INTEGER NOT NULL DEFAULT 1,
                next_run_at TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL DEFAULT '',
                value TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_schedules_enabled_next
                ON schedules(enabled, next_run_at);

            -- Backfill existing hot entities atomically.
            INSERT OR REPLACE INTO projects(id, name, path, archived, updated_at, value)
            SELECT
                id,
                COALESCE(json_extract(value, '$.name'), ''),
                COALESCE(json_extract(value, '$.path'), ''),
                CASE WHEN COALESCE(json_extract(value, '$.archived'), 0) != 0 THEN 1 ELSE 0 END,
                COALESCE(json_extract(value, '$.updated_at'), ''),
                value
            FROM entities
            WHERE kind = 'project';

            INSERT OR REPLACE INTO threads(id, workspace_id, title, pinned, archived, updated_at, value)
            SELECT
                id,
                COALESCE(json_extract(value, '$.workspace_id'), 'default'),
                COALESCE(json_extract(value, '$.title'), ''),
                CASE WHEN COALESCE(json_extract(value, '$.pinned'), 0) != 0 THEN 1 ELSE 0 END,
                CASE WHEN COALESCE(json_extract(value, '$.archived'), 0) != 0 THEN 1 ELSE 0 END,
                COALESCE(json_extract(value, '$.updated_at'), ''),
                value
            FROM entities
            WHERE kind = 'thread';

            INSERT OR REPLACE INTO schedules(id, thread_id, workspace_id, enabled, next_run_at, updated_at, value)
            SELECT
                id,
                COALESCE(json_extract(value, '$.thread_id'), ''),
                COALESCE(json_extract(value, '$.workspace_id'), 'default'),
                CASE WHEN COALESCE(json_extract(value, '$.enabled'), 1) != 0 THEN 1 ELSE 0 END,
                COALESCE(json_extract(value, '$.next_run_at'), ''),
                COALESCE(json_extract(value, '$.updated_at'), ''),
                value
            FROM entities
            WHERE kind = 'schedule';

            -- Keep relational tables strictly synchronized on all writes to entities.
            CREATE TRIGGER IF NOT EXISTS trg_entities_sync_projects_insert
            AFTER INSERT ON entities WHEN NEW.kind = 'project'
            BEGIN
                INSERT INTO projects(id, name, path, archived, updated_at, value)
                VALUES(
                    NEW.id,
                    COALESCE(json_extract(NEW.value, '$.name'), ''),
                    COALESCE(json_extract(NEW.value, '$.path'), ''),
                    CASE WHEN COALESCE(json_extract(NEW.value, '$.archived'), 0) != 0 THEN 1 ELSE 0 END,
                    COALESCE(json_extract(NEW.value, '$.updated_at'), ''),
                    NEW.value
                )
                ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    path = excluded.path,
                    archived = excluded.archived,
                    updated_at = excluded.updated_at,
                    value = excluded.value;
            END;

            CREATE TRIGGER IF NOT EXISTS trg_entities_sync_projects_update
            AFTER UPDATE ON entities WHEN NEW.kind = 'project'
            BEGIN
                INSERT INTO projects(id, name, path, archived, updated_at, value)
                VALUES(
                    NEW.id,
                    COALESCE(json_extract(NEW.value, '$.name'), ''),
                    COALESCE(json_extract(NEW.value, '$.path'), ''),
                    CASE WHEN COALESCE(json_extract(NEW.value, '$.archived'), 0) != 0 THEN 1 ELSE 0 END,
                    COALESCE(json_extract(NEW.value, '$.updated_at'), ''),
                    NEW.value
                )
                ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    path = excluded.path,
                    archived = excluded.archived,
                    updated_at = excluded.updated_at,
                    value = excluded.value;
            END;

            CREATE TRIGGER IF NOT EXISTS trg_entities_sync_projects_delete
            AFTER DELETE ON entities WHEN OLD.kind = 'project'
            BEGIN
                DELETE FROM projects WHERE id = OLD.id;
            END;

            CREATE TRIGGER IF NOT EXISTS trg_entities_sync_threads_insert
            AFTER INSERT ON entities WHEN NEW.kind = 'thread'
            BEGIN
                INSERT INTO threads(id, workspace_id, title, pinned, archived, updated_at, value)
                VALUES(
                    NEW.id,
                    COALESCE(json_extract(NEW.value, '$.workspace_id'), 'default'),
                    COALESCE(json_extract(NEW.value, '$.title'), ''),
                    CASE WHEN COALESCE(json_extract(NEW.value, '$.pinned'), 0) != 0 THEN 1 ELSE 0 END,
                    CASE WHEN COALESCE(json_extract(NEW.value, '$.archived'), 0) != 0 THEN 1 ELSE 0 END,
                    COALESCE(json_extract(NEW.value, '$.updated_at'), ''),
                    NEW.value
                )
                ON CONFLICT(id) DO UPDATE SET
                    workspace_id = excluded.workspace_id,
                    title = excluded.title,
                    pinned = excluded.pinned,
                    archived = excluded.archived,
                    updated_at = excluded.updated_at,
                    value = excluded.value;
            END;

            CREATE TRIGGER IF NOT EXISTS trg_entities_sync_threads_update
            AFTER UPDATE ON entities WHEN NEW.kind = 'thread'
            BEGIN
                INSERT INTO threads(id, workspace_id, title, pinned, archived, updated_at, value)
                VALUES(
                    NEW.id,
                    COALESCE(json_extract(NEW.value, '$.workspace_id'), 'default'),
                    COALESCE(json_extract(NEW.value, '$.title'), ''),
                    CASE WHEN COALESCE(json_extract(NEW.value, '$.pinned'), 0) != 0 THEN 1 ELSE 0 END,
                    CASE WHEN COALESCE(json_extract(NEW.value, '$.archived'), 0) != 0 THEN 1 ELSE 0 END,
                    COALESCE(json_extract(NEW.value, '$.updated_at'), ''),
                    NEW.value
                )
                ON CONFLICT(id) DO UPDATE SET
                    workspace_id = excluded.workspace_id,
                    title = excluded.title,
                    pinned = excluded.pinned,
                    archived = excluded.archived,
                    updated_at = excluded.updated_at,
                    value = excluded.value;
            END;

            CREATE TRIGGER IF NOT EXISTS trg_entities_sync_threads_delete
            AFTER DELETE ON entities WHEN OLD.kind = 'thread'
            BEGIN
                DELETE FROM threads WHERE id = OLD.id;
            END;

            CREATE TRIGGER IF NOT EXISTS trg_entities_sync_schedules_insert
            AFTER INSERT ON entities WHEN NEW.kind = 'schedule'
            BEGIN
                INSERT INTO schedules(id, thread_id, workspace_id, enabled, next_run_at, updated_at, value)
                VALUES(
                    NEW.id,
                    COALESCE(json_extract(NEW.value, '$.thread_id'), ''),
                    COALESCE(json_extract(NEW.value, '$.workspace_id'), 'default'),
                    CASE WHEN COALESCE(json_extract(NEW.value, '$.enabled'), 1) != 0 THEN 1 ELSE 0 END,
                    COALESCE(json_extract(NEW.value, '$.next_run_at'), ''),
                    COALESCE(json_extract(NEW.value, '$.updated_at'), ''),
                    NEW.value
                )
                ON CONFLICT(id) DO UPDATE SET
                    thread_id = excluded.thread_id,
                    workspace_id = excluded.workspace_id,
                    enabled = excluded.enabled,
                    next_run_at = excluded.next_run_at,
                    updated_at = excluded.updated_at,
                    value = excluded.value;
            END;

            CREATE TRIGGER IF NOT EXISTS trg_entities_sync_schedules_update
            AFTER UPDATE ON entities WHEN NEW.kind = 'schedule'
            BEGIN
                INSERT INTO schedules(id, thread_id, workspace_id, enabled, next_run_at, updated_at, value)
                VALUES(
                    NEW.id,
                    COALESCE(json_extract(NEW.value, '$.thread_id'), ''),
                    COALESCE(json_extract(NEW.value, '$.workspace_id'), 'default'),
                    CASE WHEN COALESCE(json_extract(NEW.value, '$.enabled'), 1) != 0 THEN 1 ELSE 0 END,
                    COALESCE(json_extract(NEW.value, '$.next_run_at'), ''),
                    COALESCE(json_extract(NEW.value, '$.updated_at'), ''),
                    NEW.value
                )
                ON CONFLICT(id) DO UPDATE SET
                    thread_id = excluded.thread_id,
                    workspace_id = excluded.workspace_id,
                    enabled = excluded.enabled,
                    next_run_at = excluded.next_run_at,
                    updated_at = excluded.updated_at,
                    value = excluded.value;
            END;

            CREATE TRIGGER IF NOT EXISTS trg_entities_sync_schedules_delete
            AFTER DELETE ON entities WHEN OLD.kind = 'schedule'
            BEGIN
                DELETE FROM schedules WHERE id = OLD.id;
            END;
        ",
    },
];

#[cfg(test)]
pub(crate) const LATEST_SCHEMA_VERSION: i64 = 3;

pub(crate) fn apply(conn: &mut Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations(
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );",
    )?;
    let current: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )?;
    for migration in MIGRATIONS {
        if migration.version <= current {
            continue;
        }
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute_batch(migration.sql)?;
        tx.execute(
            "INSERT INTO schema_migrations(version, name, applied_at) VALUES(?, ?, ?)",
            params![migration.version, migration.name, now()],
        )?;
        tx.commit()?;
    }
    Ok(())
}

pub(crate) fn current_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )?)
}
