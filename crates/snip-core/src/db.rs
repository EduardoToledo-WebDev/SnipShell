use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};

use crate::models::{Entry, EntryKind, NewEntry};

pub struct DbHandle {
    conn: Option<Connection>,
    pub degraded_reason: Option<String>,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn default_db_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
        .join(".local")
        .join("share")
        .join("snipnote")
        .join("snipnote.db")
}

impl DbHandle {
    pub fn open_default() -> Self {
        Self::open_at(&default_db_path())
    }

    pub fn open_at(path: &Path) -> Self {
        if let Some(parent) = path.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                return Self {
                    conn: None,
                    degraded_reason: Some(format!("No se pudo crear directorio DB: {e}")),
                };
            }
        }

        match Connection::open(path) {
            Ok(conn) => Self::init_conn(conn),
            Err(e) => Self {
                conn: None,
                degraded_reason: Some(format!("No se pudo abrir snipnote.db: {e}")),
            },
        }
    }

    pub fn open_in_memory() -> Self {
        match Connection::open_in_memory() {
            Ok(conn) => Self::init_conn(conn),
            Err(e) => Self {
                conn: None,
                degraded_reason: Some(format!("SQLite in-memory error: {e}")),
            },
        }
    }

    fn init_conn(conn: Connection) -> Self {
        let schema_sql = "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 3000;
            PRAGMA foreign_keys = ON;
            PRAGMA temp_store = MEMORY;

            CREATE TABLE IF NOT EXISTS entries (
                id              INTEGER PRIMARY KEY AUTOINCREMENT,
                kind            TEXT NOT NULL CHECK (kind IN ('snippet', 'ssh_host', 'note')),
                alias           TEXT NOT NULL UNIQUE,
                title           TEXT NOT NULL DEFAULT '',
                payload         TEXT NOT NULL,
                ssh_port        INTEGER NOT NULL DEFAULT 22,
                ssh_key_path    TEXT NULL,
                ssh_extra_args  TEXT NULL,
                tags            TEXT NOT NULL DEFAULT '',
                use_count       INTEGER NOT NULL DEFAULT 0,
                last_used_at    INTEGER NULL,
                created_at      INTEGER NOT NULL,
                updated_at      INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_entries_kind_frecency
                ON entries(kind, use_count DESC, last_used_at DESC);

            CREATE TABLE IF NOT EXISTS shell_history (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id  TEXT NOT NULL,
                block_id    INTEGER NOT NULL,
                command     TEXT NOT NULL,
                cwd         TEXT NOT NULL,
                exit_code   INTEGER NULL,
                duration_ms INTEGER NULL,
                started_at  INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_history_started ON shell_history(started_at DESC);
            CREATE INDEX IF NOT EXISTS idx_history_cmd ON shell_history(command);

            CREATE TABLE IF NOT EXISTS dir_frecency (
                path             TEXT PRIMARY KEY,
                score            REAL NOT NULL DEFAULT 1.0,
                access_count     INTEGER NOT NULL DEFAULT 1,
                last_accessed_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_frecency_score ON dir_frecency(score DESC);
        ";

        if let Err(e) = conn.execute_batch(schema_sql) {
            return Self {
                conn: None,
                degraded_reason: Some(format!("Error inicializando esquema SQLite: {e}")),
            };
        }

        Self {
            conn: Some(conn),
            degraded_reason: None,
        }
    }

    pub fn is_available(&self) -> bool {
        self.conn.is_some()
    }

    pub fn save_entry(&self, entry: &NewEntry, force: bool) -> Result<(), String> {
        let Some(conn) = &self.conn else {
            return Err("Base de datos no disponible (modo degradado)".into());
        };
        let ts = now_secs();
        let tags_norm = entry
            .tags
            .split(',')
            .map(|t| t.trim().to_lowercase())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(",");

        let sql = if force {
            "INSERT INTO entries (kind, alias, title, payload, ssh_port, ssh_key_path, ssh_extra_args, tags, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
             ON CONFLICT(alias) DO UPDATE SET
                kind = excluded.kind,
                title = excluded.title,
                payload = excluded.payload,
                ssh_port = excluded.ssh_port,
                ssh_key_path = excluded.ssh_key_path,
                ssh_extra_args = excluded.ssh_extra_args,
                tags = excluded.tags,
                updated_at = excluded.updated_at"
        } else {
            "INSERT INTO entries (kind, alias, title, payload, ssh_port, ssh_key_path, ssh_extra_args, tags, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)"
        };

        conn.execute(
            sql,
            params![
                entry.kind.as_str(),
                entry.alias,
                entry.title,
                entry.payload,
                entry.ssh_port as i64,
                entry.ssh_key_path,
                entry.ssh_extra_args,
                tags_norm,
                ts,
            ],
        )
        .map(|_| ())
        .map_err(|e| format!("Error guardando '{}': {e}", entry.alias))
    }

    pub fn get_by_alias(&self, alias: &str) -> Option<Entry> {
        let conn = self.conn.as_ref()?;
        conn.query_row(
            "SELECT id, kind, alias, title, payload, ssh_port, ssh_key_path, ssh_extra_args, tags, use_count, last_used_at, created_at, updated_at
             FROM entries WHERE alias = ?1",
            params![alias],
            Self::map_entry,
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn list_entries(&self, kind_filter: Option<EntryKind>, tag_filter: Option<&str>) -> Vec<Entry> {
        let Some(conn) = &self.conn else {
            return Vec::new();
        };

        let mut stmt = match conn.prepare(
            "SELECT id, kind, alias, title, payload, ssh_port, ssh_key_path, ssh_extra_args, tags, use_count, last_used_at, created_at, updated_at
             FROM entries ORDER BY use_count DESC, last_used_at DESC, id DESC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };

        let rows = match stmt.query_map([], Self::map_entry) {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };

        rows.filter_map(|r| r.ok())
            .filter(|e| kind_filter.map(|k| e.kind == k).unwrap_or(true))
            .filter(|e| match tag_filter {
                Some(t) => {
                    let needle = t.trim().to_lowercase();
                    e.tags.split(',').any(|tag| tag == needle)
                }
                None => true,
            })
            .collect()
    }

    pub fn delete_by_alias(&self, alias: &str) -> Result<bool, String> {
        let Some(conn) = &self.conn else {
            return Err("Base de datos no disponible".into());
        };
        let affected = conn
            .execute("DELETE FROM entries WHERE alias = ?1", params![alias])
            .map_err(|e| format!("Error eliminando '{alias}': {e}"))?;
        Ok(affected > 0)
    }

    pub fn mark_entry_used(&self, alias: &str) {
        if let Some(conn) = &self.conn {
            let _ = conn.execute(
                "UPDATE entries SET use_count = use_count + 1, last_used_at = ?1 WHERE alias = ?2",
                params![now_secs(), alias],
            );
        }
    }

    pub fn update_ssh_key(&self, alias: &str, key_path: &str) {
        if let Some(conn) = &self.conn {
            let _ = conn.execute(
                "UPDATE entries SET ssh_key_path = ?1, updated_at = ?2 WHERE alias = ?3",
                params![key_path, now_secs(), alias],
            );
        }
    }

    pub fn record_history(
        &self,
        session_id: &str,
        block_id: usize,
        command: &str,
        cwd: &str,
        exit_code: Option<i32>,
        duration_ms: Option<u128>,
    ) {
        if let Some(conn) = &self.conn {
            let _ = conn.execute(
                "INSERT INTO shell_history (session_id, block_id, command, cwd, exit_code, duration_ms, started_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    session_id,
                    block_id as i64,
                    command,
                    cwd,
                    exit_code,
                    duration_ms.map(|d| d as i64),
                    now_millis(),
                ],
            );
        }
    }

    pub fn recent_history(&self, limit: usize) -> Vec<String> {
        let Some(conn) = &self.conn else {
            return Vec::new();
        };
        let mut stmt = match conn.prepare(
            "SELECT command FROM shell_history ORDER BY id DESC LIMIT ?1",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let Ok(rows) = stmt.query_map(params![limit as i64], |r| r.get::<_, String>(0)) else {
            return Vec::new();
        };
        let mut out: Vec<String> = rows.filter_map(|r| r.ok()).collect();
        out.reverse();
        out
    }

    pub fn record_dir_visit(&self, path: &str) {
        let Some(conn) = &self.conn else {
            return;
        };
        let now = now_secs();
        let existing: Option<(f64, i64, i64)> = conn
            .query_row(
                "SELECT score, access_count, last_accessed_at FROM dir_frecency WHERE path = ?1",
                params![path],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .ok()
            .flatten();

        let (new_score, new_count) = match existing {
            Some((old_score, count, last_ts)) => {
                let dt_hours = ((now - last_ts).max(0) as f64) / 3600.0;
                let decayed = old_score * (-0.03 * dt_hours).exp() + 1.0;
                (decayed, count + 1)
            }
            None => (1.0, 1),
        };

        let _ = conn.execute(
            "INSERT INTO dir_frecency (path, score, access_count, last_accessed_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(path) DO UPDATE SET
                score = excluded.score,
                access_count = excluded.access_count,
                last_accessed_at = excluded.last_accessed_at",
            params![path, new_score, new_count, now],
        );
    }

    pub fn query_z(&self, fragment: &str) -> Option<String> {
        let conn = self.conn.as_ref()?;
        let mut stmt = conn
            .prepare("SELECT path, score FROM dir_frecency ORDER BY score DESC")
            .ok()?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)))
            .ok()?;

        let needle = fragment.to_lowercase();
        let mut best: Option<(String, f64)> = None;

        for (path, score) in rows.filter_map(|r| r.ok()) {
            let lower = path.to_lowercase();
            if lower.contains(&needle) && Path::new(&path).is_dir() {
                let last_seg = Path::new(&path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                let bonus = if last_seg.contains(&needle) { 100.0 } else { 0.0 };
                let rank = score + bonus;
                if best.as_ref().map(|(_, b)| rank > *b).unwrap_or(true) {
                    best = Some((path, rank));
                }
            }
        }
        best.map(|(p, _)| p)
    }

    fn map_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<Entry> {
        let kind_str: String = row.get(1)?;
        let port: i64 = row.get(5)?;
        Ok(Entry {
            id: row.get(0)?,
            kind: EntryKind::from_str(&kind_str),
            alias: row.get(2)?,
            title: row.get(3)?,
            payload: row.get(4)?,
            ssh_port: port.clamp(1, 65535) as u16,
            ssh_key_path: row.get(6)?,
            ssh_extra_args: row.get(7)?,
            tags: row.get(8)?,
            use_count: row.get(9)?,
            last_used_at: row.get(10)?,
            created_at: row.get(11)?,
            updated_at: row.get(12)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_queries_and_updates_frecency() {
        let db = DbHandle::open_in_memory();
        assert!(db.is_available());

        let entry = NewEntry {
            kind: EntryKind::Snippet,
            alias: "dclean".into(),
            title: "Limpiar docker".into(),
            payload: "docker system prune -af".into(),
            ssh_port: 22,
            ssh_key_path: None,
            ssh_extra_args: None,
            tags: "Docker, Cleanup".into(),
        };
        db.save_entry(&entry, false).unwrap();

        let fetched = db.get_by_alias("dclean").unwrap();
        assert_eq!(fetched.tags, "docker,cleanup");
        db.mark_entry_used("dclean");
        assert_eq!(db.get_by_alias("dclean").unwrap().use_count, 1);

        let filtered = db.list_entries(Some(EntryKind::Snippet), Some("docker"));
        assert_eq!(filtered.len(), 1);
    }

    #[test]
    fn records_history_and_z_frecency() {
        let db = DbHandle::open_in_memory();
        db.record_history("s1", 1, "git status", "/tmp", Some(0), Some(12));
        let hist = db.recent_history(10);
        assert_eq!(hist, vec!["git status"]);

        db.record_dir_visit("/tmp");
        assert_eq!(db.query_z("tmp").as_deref(), Some("/tmp"));
    }
}
