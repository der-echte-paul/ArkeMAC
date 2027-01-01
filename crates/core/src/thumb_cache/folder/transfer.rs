// SPDX-License-Identifier: MIT OR Apache-2.0
//! Arke's move and copy handling for the PhotoView v1 schema. No image decoding.
use super::{Access, BATCH, Key, database_path, open, read_many, write_many};
use crate::thumb_cache::ThumbCache;
use parking_lot::Mutex;
use rusqlite::{TransactionBehavior, params};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

// Watcher deltas may arrive before the operation reports the actual names.
// Never hold a SQLite transaction or this mutex across a file operation.
static MOVING: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

/// Protect the source entries until the file operation reports its result.
#[must_use]
pub struct PhotoMoves(HashSet<String>);

impl PhotoMoves {
    /// Called by the file-operation worker immediately before the shell call.
    pub fn hold<'a>(sources: impl Iterator<Item = &'a Path>) -> Self {
        let paths: HashSet<_> = sources
            .filter(|p| p.is_absolute())
            .map(crate::path::key)
            .collect();
        let mut active = MOVING.lock();
        for path in &paths {
            *active.entry(path.clone()).or_default() += 1;
        }
        drop(active);
        Self(paths)
    }
}

impl Drop for PhotoMoves {
    fn drop(&mut self) {
        let mut active = MOVING.lock();
        for path in &self.0 {
            if let Some(count) = active.get_mut(path) {
                *count -= 1;
                if *count == 0 {
                    active.remove(path);
                }
            }
        }
    }
}

pub(super) fn pending(path: &Path) -> bool {
    let name = crate::path::key(path);
    MOVING.lock().contains_key(&name)
}

impl ThumbCache {
    /// Reuse matching previews at confirmed destinations, before pruning missing sources.
    /// A miss or unavailable database never changes the file operation's result.
    pub fn move_photos(&self, moved: &[(PathBuf, PathBuf)]) {
        if !self.folders || moved.is_empty() {
            return;
        }
        self.invalidate_paths(moved.iter().flat_map(|(a, b)| [a, b]));
        let mut renames: HashMap<&Path, Vec<(&Path, &Path)>> = HashMap::new();
        let mut across = Vec::new();
        for (from, to) in moved {
            if from == to || !from.is_absolute() || !to.is_absolute() {
                continue;
            }
            let Some(parent) = from.parent() else {
                continue;
            };
            if Some(parent) == to.parent() {
                renames.entry(parent).or_default().push((from, to));
            } else {
                across.push((from.as_path(), to.as_path()));
            }
        }
        transfer(&across, Transfer::Move);
        for (dir, pairs) in renames {
            let _ = rename(dir, &pairs);
        }
    }

    /// Keep the originals in both caches, including when duplicating beside them.
    pub fn copy_photos(&self, copied: &[(PathBuf, PathBuf)]) {
        if !self.folders || copied.is_empty() {
            return;
        }
        self.invalidate_paths(copied.iter().map(|(_, to)| to));
        let paths: Vec<_> = copied
            .iter()
            .filter(|(from, to)| from != to && from.is_absolute() && to.is_absolute())
            .map(|(from, to)| (from.as_path(), to.as_path()))
            .collect();
        transfer(&paths, Transfer::Copy);
    }

    fn invalidate_paths<'a>(&self, paths: impl Iterator<Item = &'a PathBuf>) {
        // A replaced file can have the same size and timestamp as its successor.
        let changed: HashSet<_> = paths.collect();
        let mut memory = self.memory.lock();
        memory.map.retain(|key, _| !changed.contains(&key.path));
        memory.bytes = memory.map.values().map(|(bytes, _)| bytes.len()).sum();
    }
}

fn destination(to: &Path) -> Option<Key<'_>> {
    let info = fs::symlink_metadata(to).ok()?;
    if !info.is_file() {
        return None;
    }
    Key::new(to, info.len(), info.modified().ok()?)
}

#[derive(Clone, Copy)]
enum Transfer {
    Move,
    Copy,
}

fn transfer(paths: &[(&Path, &Path)], kind: Transfer) {
    // Preserve operation order for repeated target names. Copy bytes in bounded
    // chunks, closing the source before opening even a same-directory target.
    for run in paths.chunk_by(|a, b| a.0.parent() == b.0.parent() && a.1.parent() == b.1.parent()) {
        for chunk in run.chunks(BATCH) {
            let pairs: Vec<_> = chunk
                .iter()
                .filter_map(|&(from, to)| eligible(from, to, kind))
                .collect();
            let sources: Vec<_> = pairs.iter().map(|(source, _)| source).collect();
            let hits = read_many(&sources);
            let entries: Vec<_> = pairs
                .iter()
                .zip(&hits)
                .filter_map(|((_, to), hit)| {
                    let (px, image) = hit.as_ref()?;
                    Some((to, *px, image.as_slice()))
                })
                .collect();
            // Transferred previews must never evict existing ones.
            let _ = write_many(&entries, false);
        }
    }
}

fn eligible<'a>(from: &'a Path, to: &'a Path, kind: Transfer) -> Option<(Key<'a>, Key<'a>)> {
    // Compressed bytes are read only if the new file still matches the cached stamp.
    // Open the target only on a hit. Never lock two databases at the same time.
    if !from.parent()?.join(".photoview.db").is_file() {
        return None;
    }
    let target = destination(to)?;
    let source = Key {
        path: from,
        name: from.file_name()?.to_str()?,
        database: database_path(from.parent()?)?,
        ..target
    };
    let valid = match kind {
        Transfer::Copy => source.current(),
        Transfer::Move => {
            fs::symlink_metadata(from).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        }
    };
    if !valid {
        return None;
    }
    Some((source, target))
}

fn rename(dir: &Path, pairs: &[(&Path, &Path)]) -> Option<()> {
    let database = database_path(dir)?;
    let mut db = open(&database, Access::Update)?;
    let ready: Vec<_> = pairs
        .iter()
        .filter_map(|(from, to)| Some((from.file_name()?.to_str()?, destination(to)?)))
        .collect();
    if ready.is_empty() {
        return Some(());
    }

    // Stage under unique non-text keys so cycles and chains cannot clobber
    // the next source. The temporary keys are never visible to another reader.
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .ok()?;
    tx.execute_batch("PRAGMA secure_delete=ON").ok()?;
    let mut staged = Vec::new();
    {
        let mut stage = tx
            .prepare(
                "UPDATE thumbnails SET name=CAST(rowid AS BLOB)
             WHERE name=? AND size=? AND modified=? RETURNING rowid",
            )
            .ok()?;
        for (old, key) in ready {
            if key.current() {
                match stage.query_row(params![old, key.size, key.modified], |r| r.get::<_, i64>(0))
                {
                    Ok(id) => staged.push((id, key.name)),
                    Err(rusqlite::Error::QueryReturnedNoRows) => {}
                    Err(_) => return None,
                }
            }
        }
    }
    {
        let mut finish = tx
            .prepare("UPDATE OR REPLACE thumbnails SET name=? WHERE rowid=?")
            .ok()?;
        for (id, name) in staged {
            finish.execute(params![name, id]).ok()?;
        }
    }
    tx.commit().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(path: &Path, image: &[u8]) {
        fs::write(path, image).unwrap();
        destination(path).unwrap().write(256, image).unwrap();
    }

    #[test]
    fn copying_preserves_exact_preview_in_both_folders_and_beside_original() {
        let dir = tempfile::tempdir().unwrap();
        let next = tempfile::tempdir().unwrap();
        let from = dir.path().join("original.dng");
        let beside = dir.path().join("original 2.dng");
        let to = next.path().join("elsewhere.dng");
        put(&from, b"encoded preview");
        // Hard links give the copies the same timestamp on every platform.
        fs::hard_link(&from, &beside).unwrap();
        fs::hard_link(&from, &to).unwrap();
        let cache = ThumbCache::photo_folders(0);
        cache.copy_photos(&[(from.clone(), beside.clone()), (from.clone(), to.clone())]);
        for path in [from, beside, to] {
            assert_eq!(
                destination(&path).unwrap().read(),
                Some((256, b"encoded preview".to_vec()))
            );
        }
    }

    #[test]
    fn stale_or_changed_copy_never_creates_a_database() {
        let dir = tempfile::tempdir().unwrap();
        let next = tempfile::tempdir().unwrap();
        let from = dir.path().join("original.jpg");
        let to = next.path().join("copy.jpg");
        let cache = ThumbCache::photo_folders(0);
        put(&from, b"old");
        fs::write(&to, b"different").unwrap();
        cache.copy_photos(&[(from.clone(), to.clone())]);
        fs::rename(&from, &to).unwrap();
        fs::write(&from, b"changed").unwrap();
        cache.copy_photos(&[(from, to)]);
        assert!(!next.path().join(".photoview.db").exists());
    }

    #[test]
    fn swapping_two_names_preserves_both_original_blobs() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.jpg");
        let b = dir.path().join("b.jpg");
        let c = dir.path().join("tmp.jpg");
        put(&a, b"one");
        put(&b, b"second");
        fs::rename(&a, &c).unwrap();
        fs::rename(&b, &a).unwrap();
        fs::rename(&c, &b).unwrap();
        let cache = ThumbCache::photo_folders(0);
        cache.move_photos(&[(a.clone(), b.clone()), (b.clone(), a.clone())]);
        assert_eq!(
            destination(&b).unwrap().read(),
            Some((256, b"one".to_vec()))
        );
        assert_eq!(
            destination(&a).unwrap().read(),
            Some((256, b"second".to_vec()))
        );
    }

    #[test]
    fn move_reuses_bytes_but_never_an_outdated_record() {
        let dir = tempfile::tempdir().unwrap();
        let next = tempfile::tempdir().unwrap();
        let cache = ThumbCache::photo_folders(0);
        let from = dir.path().join("original.dng");
        let to = next.path().join("elsewhere.dng");
        put(&from, b"existing");
        fs::rename(&from, &to).unwrap();
        cache.move_photos(&[(from.clone(), to.clone())]);
        assert_eq!(
            destination(&to).unwrap().read(),
            Some((256, b"existing".to_vec()))
        );

        let other = next.path().join("changed.dng");
        put(&from, b"old");
        fs::write(&from, b"edited").unwrap();
        fs::rename(&from, &other).unwrap();
        cache.move_photos(&[(from, other.clone())]);
        assert!(destination(&other).unwrap().read().is_none());
    }

    #[test]
    fn uncached_move_creates_no_database() {
        let dir = tempfile::tempdir().unwrap();
        let next = tempfile::tempdir().unwrap();
        let cache = ThumbCache::photo_folders(0);
        let from = dir.path().join("original.dng");
        let to = next.path().join("another.dng");
        fs::write(&to, b"original").unwrap();
        cache.move_photos(&[(from, to)]);
        for folder in [dir, next] {
            assert!(!folder.path().join(".photoview.db").exists());
        }
    }

    #[test]
    fn transfer_batches_keep_the_right_bytes_across_misses_and_album_changes() {
        let source = tempfile::tempdir().unwrap();
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let mut pairs = Vec::new();
        for i in 0..(2 * BATCH + 3) {
            let from = source.path().join(format!("{i}.jpg"));
            let album = if i < BATCH + 2 { &first } else { &second };
            let to = album.path().join(format!("copy-{i}.jpg"));
            let image = format!("encoded-{i}");
            if i == 3 {
                fs::write(&from, image).unwrap();
            } else {
                put(&from, image.as_bytes());
            }
            fs::hard_link(&from, &to).unwrap();
            pairs.push((from, to));
        }
        fs::write(&pairs[5].1, b"changed after the listing").unwrap();
        ThumbCache::photo_folders(0).copy_photos(&pairs);
        for (i, (_, to)) in pairs.iter().enumerate() {
            let expected =
                (!matches!(i, 3 | 5)).then(|| (256, format!("encoded-{i}").into_bytes()));
            assert_eq!(destination(to).unwrap().read(), expected);
        }
    }
}
