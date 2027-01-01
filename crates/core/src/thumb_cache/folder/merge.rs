// SPDX-License-Identifier: MIT OR Apache-2.0
//! Directory merges leave the source cache in place until the worker has
//! transferred the previews of the items that actually landed.
use super::{Access, database_path, number, open, prune};
use crate::thumb_cache::ThumbCache;
use rusqlite::Connection;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

fn cache_only(dir: &Path) -> Option<Connection> {
    let db = open(&database_path(dir)?, Access::Read)?;
    // The v1 database holds only thumbnails and their primary key. Never
    // discard a database that has been extended to hold other user data.
    (number(&db, "SELECT count(*) FROM sqlite_master WHERE type='table'")? == 1).then_some(db)
}

impl ThumbCache {
    /// Recognize a PhotoView v1 database by its application ID and schema.
    /// A namesake, directory or symbolic link is still an ordinary conflict.
    pub fn has_photo_database(dir: &Path) -> bool {
        cache_only(dir).is_some()
    }

    /// A confirmed replacement may even match the previous size and date.
    /// Do not keep a higher resolution preview belonging to the former file.
    pub fn forget_replaced_photo(&self, path: &Path) {
        if self.folders {
            let _ = forget(path);
        }
    }

    /// Retry the shell's empty-folder cleanup after the transfer. A skipped
    /// file, an active journal or a busy cache keeps the folder in place.
    pub fn finish_photo_merges(&self, emptied: &[PathBuf]) {
        if !self.folders || emptied.is_empty() {
            return;
        }
        #[cfg(windows)]
        let _hold = crate::watches::hold(emptied.iter().map(PathBuf::as_path));
        // The plan lists children before parents. Retry a cacheless parent
        // only if we just removed one of its children.
        let mut parents = HashSet::new();
        for dir in emptied {
            if !dir.is_absolute() || !plain_dir(dir) {
                continue;
            }
            if (remove_empty_cache(dir).is_some() || parents.contains(dir.as_path()))
                && fs::remove_dir(dir).is_ok()
                && let Some(parent) = dir.parent()
            {
                parents.insert(parent);
            }
        }
    }
}

fn plain_dir(dir: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    meta.is_dir()
}

fn forget(path: &Path) -> Option<()> {
    let name = path.file_name()?.to_str()?;
    let db = open(&database_path(path.parent()?)?, Access::Update)?;
    db.execute("DELETE FROM thumbnails WHERE name=?", [name])
        .ok()?;
    Some(())
}

fn sole_cache(dir: &Path) -> Option<fs::Metadata> {
    let mut entries = fs::read_dir(dir).ok()?;
    let entry = entries.next()?.ok()?;
    if entry.file_name() != ".photoview.db" || entries.next().is_some() {
        return None;
    }
    let metadata = entry.metadata().ok()?;
    metadata.is_file().then_some(metadata)
}

fn remove_empty_cache(dir: &Path) -> Option<()> {
    let mut stamp = sole_cache(dir)?;
    let mut db = cache_only(dir)?;
    let nonempty = "SELECT EXISTS(SELECT 1 FROM thumbnails)";
    if number(&db, nonempty)? != 0 {
        // Old orphan entries can predate the move. Respect other active moves.
        drop(db);
        prune(dir, None)?;
        stamp = sole_cache(dir)?;
        db = cache_only(dir)?;
        if number(&db, nonempty)? != 0 {
            return None;
        }
    }
    drop(db);
    // A concurrent writer may have started a journal or replaced the database.
    let now = sole_cache(dir)?;
    if now.len() != stamp.len() || now.modified().ok()? != stamp.modified().ok()? {
        return None;
    }
    fs::remove_file(dir.join(".photoview.db")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thumb_cache::{PhotoMoves, folder::Key};

    #[test]
    fn pending_moves_and_side_files_prevent_cleanup() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("album");
        fs::create_dir(&dir).unwrap();
        let picture = dir.join("original.dng");
        fs::write(&picture, b"x").unwrap();
        let key = Key::new(&picture, 1, picture.metadata().unwrap().modified().unwrap()).unwrap();
        key.write(192, b"preview").unwrap();
        let cache = ThumbCache::photo_folders(0);
        let held = PhotoMoves::hold(std::iter::once(picture.as_path()));
        fs::rename(&picture, tmp.path().join("moved.dng")).unwrap();
        let cleanup = || cache.finish_photo_merges(std::slice::from_ref(&dir));
        cleanup();
        assert_eq!(key.read().unwrap().1, b"preview");
        drop(held);
        let side = dir.join(".photoview.db-journal");
        fs::write(&side, b"").unwrap();
        cleanup();
        assert!(side.exists() && key.database.exists());
        fs::remove_file(side).unwrap();
        cleanup();
        assert!(!dir.exists());
    }
}
