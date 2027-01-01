// SPDX-License-Identifier: MIT OR Apache-2.0
// PhotoView folder cache v1. Arke adds a guard for active moves (2027-01-01).
mod merge;
mod requests;
pub(super) use requests::Requests;
pub(super) mod transfer;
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
        let database = database_path(path.parent()?)?;
        Some(Self { path, database, name, size: size.try_into().ok()?, modified: ticks(modified)? })
    }

    fn current(&self) -> bool {
        fs::symlink_metadata(self.path).is_ok_and(|info| {
            info.is_file()
                && i64::try_from(info.len()) == Ok(self.size)
                && info.modified().ok().and_then(ticks) == Some(self.modified)
        })
    }

    #[cfg(test)]
    pub(super) fn read(&self) -> Option<(u32, Vec<u8>)> {
        read_many(&[self]).pop()?
    }

    #[cfg(test)]
    pub(super) fn write(&self, pixels: u32, image: &[u8]) -> Option<()> {
        (write_many(&[(self, pixels, image)], true)? == 1).then_some(())
    }
}

// One short-lived connection per album batch. Never keep a database open while
// decoding a picture or waiting for the UI, since the folder itself can move.
type Hit = (u32, Vec<u8>);
pub(super) const BATCH: usize = 8;

pub(super) fn read_many(keys: &[&Key<'_>]) -> Vec<Option<Hit>> {
    let Some(first) = keys.first() else { return Vec::new() };
    let Some(db) = open(&first.database, Access::Read) else {
        return vec![None; keys.len()];
    };
    read_on(&db, keys)
}

fn read_on(db: &Connection, keys: &[&Key<'_>]) -> Vec<Option<Hit>> {
    let Some(first) = keys.first() else { return Vec::new() };
    // A single snapshot for the group avoids dropping and reacquiring the
    // file lock between rows. There is no image decoding inside a transaction.
    let Ok(_snapshot) = db.unchecked_transaction() else { return vec![None; keys.len()] };
    let Ok(mut query) = db.prepare(
        "SELECT pixels,image FROM thumbnails WHERE name=? AND size=? AND modified=?
         AND pixels BETWEEN 1 AND 512 AND typeof(image)='blob' AND length(image) BETWEEN 1 AND ?",
    ) else { return vec![None; keys.len()] };
    keys.iter().map(|key| {
        if key.database != first.database {
            return None;
        }
        query.query_row(params![key.name, key.size, key.modified, LIMIT],
            |r| Ok((r.get(0)?, r.get(1)?))).ok()
    }).collect()
}

type Entry<'a> = (&'a Key<'a>, u32, &'a [u8]);

fn valid(database: &Path, (key, pixels, image): &Entry<'_>) -> bool {
    key.database == database && (1..=512).contains(pixels)
        && !image.is_empty() && image.len() <= LIMIT && key.current()
}

pub(super) fn write_many(entries: &[Entry<'_>], allow_eviction: bool) -> Option<usize> {
    let database = &entries.first()?.0.database;
    if entries.len() > BATCH || !entries.iter().any(|e| valid(database, e)) {
        return None;
    }
    let mut db = open(database, Access::Create)?;
    write_on(&mut db, entries, allow_eviction)
}

fn write_on(db: &mut Connection, entries: &[Entry<'_>], allow_eviction: bool) -> Option<usize> {
    let database = &entries.first()?.0.database;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).ok()?;
    // Check once more after acquiring the lock: a move or cleanup can win the race.
    let mut count = 0;
    {
        let mut insert = tx.prepare(
            "INSERT INTO thumbnails(name,size,modified,pixels,image) VALUES(?,?,?,?,?)
             ON CONFLICT(name) DO UPDATE SET size=excluded.size, modified=excluded.modified,
             pixels=excluded.pixels, image=excluded.image
             WHERE size!=excluded.size OR modified!=excluded.modified OR pixels<=excluded.pixels",
        ).ok()?;
        for &(key, pixels, image) in entries.iter().filter(|entry| valid(database, entry)) {
            if count == 0 {
                make_room(&tx, allow_eviction)?;
            }
            insert.execute(params![key.name, key.size, key.modified, pixels, image]).ok()?;
            count += 1;
        }
    }
    tx.commit().ok()?;
    Some(count)
}

fn make_room(tx: &Connection, allow_eviction: bool) -> Option<()> {
    let used = number(tx, "PRAGMA page_count")? - number(tx, "PRAGMA freelist_count")?;
    if used.checked_mul(number(tx, "PRAGMA page_size")?)? >= CAP {
        if !allow_eviction {
            return None;
        }
        tx.execute_batch("PRAGMA secure_delete=ON").ok()?;
        tx.execute("DELETE FROM thumbnails WHERE rowid IN (SELECT rowid FROM thumbnails ORDER BY rowid LIMIT 512)", []).ok()?;
    }
    Some(())
}

fn number(db: &Connection, sql: &str) -> Option<i64> {
    db.query_row(sql, [], |row| row.get(0)).ok()
}

enum Access { Read, Update, Create }

fn database_path(parent: &Path) -> Option<PathBuf> {
    if !parent.is_absolute() {
        return None;
    }
    // NOFOLLOW also checks ancestor directories, including macOS /var.
    #[cfg(unix)]
    let parent = parent.canonicalize().ok()?;
    Some(parent.join(".photoview.db"))
}

fn open(database: &Path, access: Access) -> Option<Connection> {
    let missing = match fs::symlink_metadata(database) {
        Ok(info) if info.is_file() => false,
        Err(e) if matches!(access, Access::Create) && e.kind() == std::io::ErrorKind::NotFound => true,
        _ => return None,
    };
    let mut flags = OpenFlags::SQLITE_OPEN_NOFOLLOW;
    flags |= if matches!(access, Access::Read) { OpenFlags::SQLITE_OPEN_READ_ONLY } else { OpenFlags::SQLITE_OPEN_READ_WRITE };
    if missing {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let mut db = Connection::open_with_flags(database, flags).ok()?;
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

// A full sweep compares against the actual directory, never a filtered UI
// listing. A failed enumeration cannot turn into a mass deletion.
fn candidates(db: &Connection, dir: &Path) -> Option<Vec<String>> {
    let mut query = db.prepare("SELECT name FROM thumbnails WHERE length(name) BETWEEN 1 AND 1024").ok()?;
    let mut missing = query.query_map([], |r| r.get::<_, String>(0)).ok()?
        .collect::<Result<std::collections::HashSet<_>, _>>().ok()?;
    for entry in fs::read_dir(dir).ok()? {
        if let Some(name) = entry.ok()?.file_name().to_str() {
            missing.remove(name);
        }
    }
    Some(missing.into_iter().collect())
}

fn absent(dir: &Path, name: &str) -> bool {
    // Names from a copied database are untrusted. Never probe outside the album.
    Path::new(name).file_name() == Some(std::ffi::OsStr::new(name))
        && !name.contains('\0')
        && !(cfg!(windows) && name.contains(':'))
        && fs::symlink_metadata(dir.join(name)).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

// A specific removal or a full sweep. Never create a database for maintenance.
// Competing writers, read-only media and access errors can wait for the next visit.
pub(super) fn prune(dir: &Path, removed: Option<&[&str]>) -> Option<usize> {
    // Most browsed folders have no cache at all. Avoid resolving each parent.
    if !dir.is_absolute() || !fs::symlink_metadata(dir.join(".photoview.db")).ok()?.is_file() {
        return None;
    }
    let path = database_path(dir)?;
    let original = dir;
    let dir = path.parent()?;
    let mut db = open(&path, Access::Update)?;
    let (all, borrowed);
    let names = if let Some(names) = removed {
        names
    } else {
        all = candidates(&db, dir)?;
        borrowed = all.iter().map(String::as_str).collect::<Vec<_>>();
        &borrowed
    };
    let mut count = 0;
    for batch in names.chunks(128) {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).ok()?;
        tx.execute_batch("PRAGMA secure_delete=ON").ok()?;
        {
            let mut delete = tx.prepare("DELETE FROM thumbnails WHERE name=?").ok()?;
            for &name in batch {
                if absent(dir, name) && !transfer::pending(&original.join(name)) {
                    count += delete.execute([name]).ok()?;
                }
            }
        }
        if !dir.is_dir() {
            return None;
        }
        tx.commit().ok()?;
    }
    if count > 0 {
        // Reuse small gaps. Rebuild only an empty or substantially depleted cache.
        let free = number(&db, "PRAGMA freelist_count")?;
        if free > 0 && (number(&db, "SELECT NOT EXISTS(SELECT 1 FROM thumbnails)")? != 0
            || (free >= 256 && free * 3 >= number(&db, "PRAGMA page_count")?))
        {
            let _ = db.execute_batch("VACUUM");
        }
    }
    Some(count)
}
