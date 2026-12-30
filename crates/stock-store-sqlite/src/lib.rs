//! SQLite store with a single serialized writer.
//!
//! All writes pass through one mutex-guarded write connection and run
//! inside BEGIN IMMEDIATE: validation and mutation are one transaction,
//! committed with synchronous=FULL, rolled back on any error. A bounded
//! admission counter rejects excess writers with a retryable 503
//! instead of queueing unboundedly. Reads use a small pool of read
//! connections over WAL. Official cloud: one SQLite file per tenant;
//! move to Postgres only on the triggers in the architecture plan.
pub mod db;

use rusqlite::Connection;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use stock_app::core::{CoreError, Store, R};

const MAX_WAITING_WRITERS: usize = 64;

pub struct SqliteStore {
    writer: Mutex<Connection>,
    waiting: AtomicUsize,
    readers: Mutex<Vec<Connection>>,
    path: String,
    mem_uri: Option<String>,
}

fn configure(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; \
         PRAGMA busy_timeout=5000; PRAGMA synchronous=FULL;",
    )
}

impl SqliteStore {
    pub fn open(path: &str) -> Result<Self, CoreError> {
        let mem_uri = if path == ":memory:" {
            static MEM_SEQ: AtomicUsize = AtomicUsize::new(0);
            let seq = MEM_SEQ.fetch_add(1, Ordering::Relaxed);
            Some(format!(
                "file:obs-{}-{seq}?mode=memory&cache=shared",
                std::process::id()
            ))
        } else {
            None
        };
        let open_one = |mem_uri: &Option<String>| -> Result<Connection, CoreError> {
            let conn = match mem_uri {
                Some(uri) => Connection::open_with_flags(
                    uri.clone(),
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                        | rusqlite::OpenFlags::SQLITE_OPEN_CREATE
                        | rusqlite::OpenFlags::SQLITE_OPEN_URI,
                ),
                None => Connection::open(path),
            }
            .map_err(|e| CoreError(500, e.to_string()))?;
            configure(&conn).map_err(|e| CoreError(500, e.to_string()))?;
            Ok(conn)
        };
        let write_conn = open_one(&mem_uri)?;
        db::migrate(&write_conn).map_err(|e| CoreError(500, e.to_string()))?;
        let mut readers = Vec::new();
        for _ in 0..3 {
            readers.push(open_one(&mem_uri)?);
        }
        Ok(SqliteStore {
            writer: Mutex::new(write_conn),
            waiting: AtomicUsize::new(0),
            readers: Mutex::new(readers),
            path: path.to_string(),
            mem_uri,
        })
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// Backup via VACUUM INTO (never copy a live WAL database file).
    pub fn backup_to(&self, dest: &str) -> Result<(), CoreError> {
        self.read(|conn| {
            conn.execute("VACUUM INTO ?1", [dest])
                .map_err(|e| CoreError(500, e.to_string()))?;
            Ok(())
        })
    }
}

impl Store for SqliteStore {
    fn write<T: Send>(&self, f: impl FnOnce(&Connection) -> R<T> + Send) -> R<T> {
        if self.waiting.fetch_add(1, Ordering::SeqCst) >= MAX_WAITING_WRITERS {
            self.waiting.fetch_sub(1, Ordering::SeqCst);
            return Err(CoreError(
                503,
                "write queue full; retry with the same idempotency key".into(),
            ));
        }
        let guard = self.writer.lock();
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        let conn = match guard {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        conn.execute_batch("BEGIN IMMEDIATE")
            .map_err(|e| CoreError(500, e.to_string()))?;
        let result = catch_unwind(AssertUnwindSafe(|| f(&conn)));
        match result {
            Ok(Ok(value)) => {
                conn.execute_batch("COMMIT")
                    .map_err(|e| CoreError(500, e.to_string()))?;
                Ok(value)
            }
            Ok(Err(e)) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(e)
            }
            Err(_) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(CoreError(
                    500,
                    "write panicked; transaction rolled back".into(),
                ))
            }
        }
    }

    fn read<T: Send>(&self, f: impl FnOnce(&Connection) -> R<T> + Send) -> R<T> {
        let conn = {
            let mut pool = self
                .readers
                .lock()
                .map_err(|_| CoreError(500, "reader pool poisoned".into()))?;
            pool.pop()
        };
        match conn {
            Some(conn) => {
                let result = f(&conn);
                if let Ok(mut pool) = self.readers.lock() {
                    pool.push(conn);
                }
                result
            }
            None => {
                let conn = match &self.mem_uri {
                    Some(uri) => Connection::open_with_flags(
                        uri.clone(),
                        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                            | rusqlite::OpenFlags::SQLITE_OPEN_URI,
                    ),
                    None => Connection::open(&self.path),
                }
                .map_err(|e| CoreError(500, e.to_string()))?;
                configure(&conn).map_err(|e| CoreError(500, e.to_string()))?;
                f(&conn)
            }
        }
    }
}
