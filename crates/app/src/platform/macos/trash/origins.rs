//! Keep the original path only for moves Arke can identify. No edits to
//! Finder metadata or to the trashed file (which may have other hard links).
use std::collections::HashSet;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize)]
struct Record {
    source: PathBuf,
    id: (u64, u64),
    changed: (i64, i64),
}

impl Record {
    fn new(source: &Path, meta: &fs::Metadata) -> Self {
        Self {
            source: source.to_owned(),
            id: (meta.dev(), meta.ino()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }
}

pub(super) fn directory() -> Option<PathBuf> {
    arke_platform::paths::local_dir().map(|dir| dir.join("trash-origins"))
}

fn key(path: &Path) -> String {
    let digest = Sha256::digest(path.as_os_str().as_encoded_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
}

fn record(dir: &Path, now: &Path) -> PathBuf {
    dir.join(format!("{}.{}", key(now.parent().unwrap_or(now)), key(now)))
}

// Forget items removed in Finder on the next complete scan of that bin.
// Don't touch records on disconnected volumes or created during the scan.
pub(super) fn previous(dir: &Path, root: &Path) -> HashSet<PathBuf> {
    let prefix = format!("{}.", key(root));
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let id = name.to_str()?.strip_prefix(&prefix)?;
            (id.len() == 43
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
            .then(|| entry.path())
        })
        .collect()
}

pub(super) fn observed(previous: &mut HashSet<PathBuf>, dir: &Path, now: &Path) {
    if !previous.is_empty() {
        previous.remove(&record(dir, now));
    }
}

pub(super) fn save(dir: &Path, source: &Path, now: &Path) -> io::Result<()> {
    let entry = Record::new(source, &fs::symlink_metadata(now)?);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut tmp, &entry)?;
    tmp.persist(record(dir, now))?;
    Ok(())
}

pub(super) fn read(dir: &Path, now: &Path, meta: &fs::Metadata) -> Option<PathBuf> {
    let file = record(dir, now);
    let kind = fs::symlink_metadata(&file).ok()?;
    if !kind.is_file() || kind.len() > 16384 {
        return None;
    }
    let entry: Record = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    let same =
        entry.id == (meta.dev(), meta.ino()) && entry.changed == (meta.ctime(), meta.ctime_nsec());
    (same && entry.source.is_absolute() && entry.source.file_name().is_some())
        .then_some(entry.source)
}

pub(super) fn forget(dir: &Path, now: &Path) {
    let _ = fs::remove_file(record(dir, now));
}
