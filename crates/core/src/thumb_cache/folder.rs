// SPDX-License-Identifier: MIT OR Apache-2.0
// PhotoView folder cache v1. Keep this module identical in WinRust and Arke.
// No persistent connection: folders can move or disappear between two pictures.
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const APP: i32 = i32::from_be_bytes(*b"PVTH");
const CREATE: &str = "CREATE TABLE thumbnails(name TEXT PRIMARY KEY, size INTEGER NOT NULL, modified INTEGER NOT NULL, pixels INTEGER NOT NULL, image BLOB NOT NULL)";
const LIMIT: usize = 2 << 20;
const CAP: i64 = 256 << 20;

pub(super) struct Key<'a> {
    path: &'a Path,
    database: PathBuf,
    name: &'a str,
    size: i64,
    modified: i64,
}

// Filesystem timestamps on Windows are in units of 100 ns.
fn ticks(time: SystemTime) -> Option<i64> {
    let elapsed = time.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(elapsed.as_nanos() / 100).ok()
}

impl<'a> Key<'a> {
    pub(super) fn new(path: &'a Path, size: u64, modified: SystemTime) -> Option<Self> {
        if !path.is_absolute() {
            return None;
        }
        let name = path.file_name()?.to_str()?;
        let parent = path.parent()?;
        // NOFOLLOW also checks ancestor directories, including macOS /var.
        #[cfg(unix)]
        let parent = parent.canonicalize().ok()?;
        let database = parent.join(".photoview.db");
        Some(Self { path, database, name, size: size.try_into().ok()?, modified: ticks(modified)? })
    }

    fn current(&self) -> bool {
        fs::symlink_metadata(self.path).is_ok_and(|info| {
            info.is_file()
                && i64::try_from(info.len()) == Ok(self.size)
                && info.modified().ok().and_then(ticks) == Some(self.modified)
        })
    }

    fn open(&self, write: bool) -> Option<Connection> {
        let missing = match fs::symlink_metadata(&self.database) {
            Ok(info) if info.is_file() => false,
            Err(e) if write && e.kind() == std::io::ErrorKind::NotFound => true,
            _ => return None,
        };
        let mut flags = OpenFlags::SQLITE_OPEN_NOFOLLOW;
        flags |= if write { OpenFlags::SQLITE_OPEN_READ_WRITE } else { OpenFlags::SQLITE_OPEN_READ_ONLY };
        if missing {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let mut db = Connection::open_with_flags(&self.database, flags).ok()?;
        db.busy_timeout(Duration::from_millis(100)).ok()?;
        db.execute_batch("PRAGMA trusted_schema=OFF").ok()?;
        if missing {
            // Serialize simultaneous first writers. Never adopt another application's database.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).ok()?;
            if number(&tx, "PRAGMA application_id")? == 0
                && number(&tx, "PRAGMA user_version")? == 0
                && number(&tx, "SELECT count(*) FROM sqlite_master")? == 0
            {
                tx.pragma_update(None, "application_id", APP).ok()?;
                tx.pragma_update(None, "user_version", 1).ok()?;
                tx.execute_batch(CREATE).ok()?;
            }
            tx.commit().ok()?;
        }
        if number(&db, "PRAGMA application_id")? != i64::from(APP)
            || number(&db, "PRAGMA user_version")? != 1
            || db.query_row("SELECT sql FROM sqlite_master WHERE name='thumbnails'", [], |r| r.get::<_, String>(0)).ok()? != CREATE
            || number(&db, "SELECT count(*) FROM sqlite_master WHERE type IN ('trigger','view')")? != 0
        {
            return None;
        }
        Some(db)
    }

    pub(super) fn read(&self) -> Option<(u32, Vec<u8>)> {
        let db = self.open(false)?;
        db.query_row(
            "SELECT pixels,image FROM thumbnails WHERE name=? AND size=? AND modified=?
             AND pixels BETWEEN 1 AND 512 AND typeof(image)='blob' AND length(image) BETWEEN 1 AND ?",
            params![self.name, self.size, self.modified, LIMIT],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).ok()
    }

    pub(super) fn write(&self, pixels: u32, image: &[u8]) -> Option<()> {
        if !(1..=512).contains(&pixels) || image.is_empty() || image.len() > LIMIT || !self.current() {
            return None;
        }
        let mut db = self.open(true)?;
        // Short rollback-journal transactions. No persistent WAL or shared memory files.
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).ok()?;
        let used = number(&tx, "PRAGMA page_count")? - number(&tx, "PRAGMA freelist_count")?;
        if used.checked_mul(number(&tx, "PRAGMA page_size")?)? >= CAP {
            tx.execute("DELETE FROM thumbnails WHERE rowid IN (SELECT rowid FROM thumbnails ORDER BY rowid LIMIT 512)", []).ok()?;
        }
        tx.execute(
            "INSERT INTO thumbnails(name,size,modified,pixels,image) VALUES(?,?,?,?,?)
             ON CONFLICT(name) DO UPDATE SET size=excluded.size, modified=excluded.modified,
             pixels=excluded.pixels, image=excluded.image
             WHERE size!=excluded.size OR modified!=excluded.modified OR pixels<=excluded.pixels",
            params![self.name, self.size, self.modified, pixels, image],
        ).ok()?;
        tx.commit().ok()
    }
}

fn number(db: &Connection, sql: &str) -> Option<i64> {
    db.query_row(sql, [], |row| row.get(0)).ok()
}
