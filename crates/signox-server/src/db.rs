use std::{
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use rusqlite::Connection;

use crate::error::{ApiError, ApiResult};

/// Applied in order; `PRAGMA user_version` counts the ones already applied.
/// Never edit an entry that has been released, append a new one.
const MIGRATIONS: &[&str] = &[
    include_str!("schema.sql"),
    // When the alert for a missing display was sent: the time of its last contact.
    "ALTER TABLE devices ADD COLUMN offline_alert_at INTEGER;",
    "CREATE TABLE device_groups (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        name       TEXT NOT NULL COLLATE NOCASE UNIQUE,
        created_at INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE device_group_members (
        group_id  INTEGER NOT NULL REFERENCES device_groups ON DELETE CASCADE,
        device_id INTEGER NOT NULL REFERENCES devices ON DELETE CASCADE,
        PRIMARY KEY (group_id, device_id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX device_group_members_device ON device_group_members (device_id);
    CREATE TABLE schedule_groups (
        schedule_id INTEGER NOT NULL REFERENCES schedules ON DELETE CASCADE,
        group_id    INTEGER NOT NULL REFERENCES device_groups ON DELETE CASCADE,
        PRIMARY KEY (schedule_id, group_id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX schedule_groups_group ON schedule_groups (group_id);",
    "CREATE TABLE activity (
        id INTEGER PRIMARY KEY,
        at INTEGER NOT NULL,
        actor TEXT NOT NULL,
        action TEXT NOT NULL,
        subject_id INTEGER
    ) STRICT;
    CREATE TRIGGER limit_activity AFTER INSERT ON activity BEGIN
        DELETE FROM activity WHERE id <= NEW.id - 500;
    END;",
];

/// One SQLite connection. Statements are short, so a mutex on the blocking
/// pool is simpler than a connection pool and uses less memory.
#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub(crate) const VERSION: i64 = MIGRATIONS.len() as i64;

    /// integrity_check only verifies SQLite's storage. A file with a missing
    /// table, column or trigger can still pass and claim our schema version.
    pub(crate) fn matches_schema(conn: &Connection, version: usize) -> rusqlite::Result<bool> {
        fn objects(conn: &Connection) -> rusqlite::Result<Vec<(String, String, String)>> {
            conn.prepare(
                "SELECT type, name, tbl_name FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'
                 UNION ALL
                 SELECT m.name, c.name, c.type FROM sqlite_schema m, pragma_table_info(m.name) c
                 WHERE m.type='table' AND m.name NOT LIKE 'sqlite_%' ORDER BY 1, 2, 3",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect()
        }
        let expected = Connection::open_in_memory()?;
        for sql in &MIGRATIONS[..version] {
            expected.execute_batch(sql)?;
        }
        Ok(objects(conn)? == objects(&expected)?)
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let mut conn = Connection::open(path).map_err(|e| e.to_string())?;
        prepare(&mut conn).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    /// Administrative commands can run while an older server still owns
    /// the directory. Only the server performs migrations under its lock.
    pub fn open_current(path: &Path) -> Result<Self, String> {
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|e| format!("cannot open existing {}: {e}", path.display()))?;
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if version != Self::VERSION {
            return Err(format!(
                "database schema version {version} does not match this command. Use the running server's version."
            ));
        }
        configure(&conn).map_err(|e| e.to_string())?;
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    /// Runs `f` on the blocking pool with exclusive access to the database.
    pub async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> ApiResult<T> + Send + 'static,
    ) -> ApiResult<T> {
        let conn = self.0.clone();
        tokio::task::spawn_blocking(move || {
            // A panic cannot leave a transaction open: dropping it rolls back.
            f(&mut conn.lock().unwrap_or_else(PoisonError::into_inner))
        })
        .await
        .map_err(ApiError::internal)?
    }
}

fn configure(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "cache_size", -2048)?;
    // The container has no writable directory for temporary files.
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.set_prepared_statement_cache_capacity(64);
    Ok(())
}

fn prepare(conn: &mut Connection) -> Result<(), Box<dyn std::error::Error>> {
    configure(conn)?;
    let applied: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let applied = usize::try_from(applied)?;
    if applied > MIGRATIONS.len() {
        return Err("the database was created by a newer Signox version".into());
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(applied) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i64::try_from(index + 1)?)?;
        tx.commit()?;
    }
    Ok(())
}

pub fn is_unique_violation(e: &rusqlite::Error) -> bool {
    e.sqlite_error()
        .is_some_and(|e| e.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity;

    #[test]
    fn released_migrations_are_immutable_and_upgrade_from_every_version() {
        // Digests are of the exact SQLite statements distributed in v0.2.0.
        let released = [
            "b83e3937d3d08e1caf9b7286bf78a5b4e23326ea03b1320430b83908be399896",
            "67732bb8c6c211d43145003750069693e1a1bb4275548f7f304f1b9308c60660",
            "85d0dfc88d3b3fb8b9d46b17b92782dc58f5cc5891bddfad61e474f218623d6b",
            "12be9cfcdc0f36e5f548cb958242845fdf5ac1eb63945d49665a45fd959674fe",
        ];
        for (i, digest) in released.iter().enumerate() {
            assert_eq!(
                crate::util::sha256_hex(MIGRATIONS[i].as_bytes()),
                *digest,
                "migration {}",
                i + 1
            );
            let mut conn = Connection::open_in_memory().unwrap();
            for sql in &MIGRATIONS[..=i] {
                conn.execute_batch(sql).unwrap();
            }
            conn.pragma_update(None, "user_version", (i + 1) as i64)
                .unwrap();
            conn.execute(
                "INSERT INTO devices(name,created_at) VALUES ('Lobby',1)",
                [],
            )
            .unwrap();
            assert!(Db::matches_schema(&conn, i + 1).unwrap());
            prepare(&mut conn).unwrap();
            assert!(Db::matches_schema(&conn, MIGRATIONS.len()).unwrap());
            assert_eq!(
                conn.query_row("SELECT name FROM devices WHERE id=1", [], |r| r
                    .get::<_, String>(0))
                    .unwrap(),
                "Lobby"
            );
        }
    }

    #[test]
    fn upgrading_preserves_previous_data_and_bounds_the_activity_history() {
        let mut conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..3] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 3).unwrap();
        conn.execute(
            "INSERT INTO devices(name,created_at) VALUES ('Lobby',1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO device_groups(name,created_at) VALUES ('Floor',1)",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO device_group_members VALUES (1,1)", [])
            .unwrap();
        prepare(&mut conn).unwrap();
        for i in 1..=502 {
            activity::record(&conn, "admin", "Updated display", Some(i));
        }
        prepare(&mut conn).unwrap();
        let stats: (i64, i64, i64) = conn
            .query_row(
                "SELECT count(*), min(subject_id), max(subject_id) FROM activity",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(stats, (500, 3, 502));
        assert!(
            conn.prepare("SELECT * FROM device_group_members WHERE group_id=1 AND device_id=1")
                .unwrap()
                .exists([])
                .unwrap()
        );
    }
}
