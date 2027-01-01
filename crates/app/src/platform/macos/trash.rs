//! macOS backend for Arke's Recycle Bin page. Never follow a trashed link.
mod origins;

use std::ffi::{CStr, CString, OsStr, c_char, c_void};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, UNIX_EPOCH};

use crate::shell::{ItemFailure, OpOutcome, OpProgress, RecycledItem, ShellError};
use arke_core::failure::FailReason;

unsafe extern "C" {
    fn arke_trash_roots(
        context: *mut c_void,
        visit: unsafe extern "C" fn(*mut c_void, *const c_char),
    );
    fn arke_trash_added(path: *const c_char) -> i64;
    fn arke_trash_remove(root: *const c_char, name: *const c_char, dev: u64, ino: u64) -> i32;
}

pub(crate) fn roots() -> Vec<PathBuf> {
    unsafe extern "C" fn add(context: *mut c_void, path: *const c_char) {
        // SAFETY: the native enumerator supplies a NUL-terminated path and
        // synchronously returns our exclusive vector pointer on this thread.
        let (paths, bytes) = unsafe {
            (
                &mut *context.cast::<Vec<PathBuf>>(),
                CStr::from_ptr(path).to_bytes(),
            )
        };
        paths.push(PathBuf::from(OsStr::from_bytes(bytes)));
    }
    let mut paths = Vec::<PathBuf>::new();
    // SAFETY: the callback borrows paths for this call alone.
    unsafe { arke_trash_roots(std::ptr::from_mut(&mut paths).cast(), add) };
    paths
}

fn directory(path: &Path) -> io::Result<fs::ReadDir> {
    // Includes .Trashes on a removable volume. Neither component may be a link.
    if !fs::symlink_metadata(path)?.is_dir() || path.canonicalize()? != path {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    fs::read_dir(path)
}

// An explicit launch from TopBar should still open the Trash if privacy
// settings prevent Arke itself from reading it. Never empty it here.
pub(crate) fn use_finder() -> bool {
    roots().first().is_some_and(|home| {
        directory(home).is_err() && super::open(home, &["-b", "com.apple.finder"]).is_ok()
    })
}

pub(super) fn remember(source: &Path, now: &Path) {
    if let Some(dir) = origins::directory() {
        // Not having access to the resulting item mustn't fail a successful move.
        let _ = origins::save(&dir, source, now);
    }
}

fn visible(name: &OsStr) -> bool {
    name != ".DS_Store" && name != ".localized"
}

pub(crate) fn watch_dirs() -> Vec<PathBuf> {
    roots()
        .into_iter()
        .filter(|root| directory(root).is_ok())
        .collect()
}

pub(crate) fn occupied() -> bool {
    roots().iter().any(|root| {
        directory(root).is_ok_and(|entries| entries.flatten().any(|e| visible(&e.file_name())))
    })
}

fn row(path: &Path, records: Option<&Path>) -> io::Result<RecycledItem> {
    let meta = fs::symlink_metadata(path)?;
    let now = path.to_str().ok_or(io::ErrorKind::InvalidData)?;
    let original = records.and_then(|dir| origins::read(dir, path, &meta));
    let name = original
        .as_deref()
        .unwrap_or(path)
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or(io::ErrorKind::InvalidData)?;
    let file = CString::new(now)?;
    // SAFETY: file lives for the whole call.
    let seconds = unsafe { arke_trash_added(file.as_ptr()) };
    Ok(RecycledItem {
        now: now.to_owned(),
        file_id: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        name: name.to_owned(),
        from: original
            .as_deref()
            .and_then(Path::parent)
            .map_or_default(Path::to_owned),
        deleted: u64::try_from(seconds)
            .ok()
            .filter(|s| *s > 0)
            .and_then(|s| UNIX_EPOCH.checked_add(Duration::from_secs(s))),
        is_dir: meta.is_dir(),
        size: if meta.is_dir() { 0 } else { meta.len() },
    })
}

pub(crate) fn list(found: &mut dyn FnMut(Vec<RecycledItem>) -> bool) -> Result<usize, ShellError> {
    list_in(&roots(), origins::directory().as_deref(), found)
}

fn list_in(
    bins: &[PathBuf],
    records: Option<&Path>,
    found: &mut dyn FnMut(Vec<RecycledItem>) -> bool,
) -> Result<usize, ShellError> {
    if bins.is_empty() {
        return Err(io::Error::from(io::ErrorKind::NotFound).into());
    }
    let mut skipped = 0;
    let mut batch = Vec::new();
    for (index, root) in bins.iter().enumerate() {
        let entries = match directory(root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) if index == 0 => return Err(e.into()),
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        let mut previous = records.map_or_default(|dir| origins::previous(dir, root));
        let before = skipped;
        for entry in entries {
            let Ok(entry) = entry else {
                skipped += 1;
                continue;
            };
            if !visible(&entry.file_name()) {
                continue;
            }
            let path = entry.path();
            if let Some(dir) = records {
                origins::observed(&mut previous, dir, &path);
            }
            match row(&path, records) {
                Ok(item) => batch.push(item),
                Err(_) => skipped += 1,
            }
            if batch.len() >= 128 && !found(std::mem::take(&mut batch)) {
                return Ok(skipped);
            }
        }
        if skipped == before {
            for file in previous {
                let _ = fs::remove_file(file);
            }
        }
    }
    if !batch.is_empty() {
        found(batch);
    }
    Ok(skipped)
}

fn validate(item: &RecycledItem, bins: &[PathBuf], records: Option<&Path>) -> io::Result<()> {
    let path = Path::new(&item.now);
    let Some(root) = path
        .parent()
        .filter(|dir| bins.iter().any(|bin| bin == dir))
    else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let name = path
        .file_name()
        .filter(|name| visible(name))
        .ok_or(io::ErrorKind::InvalidInput)?;
    if root.join(name).as_os_str() != path.as_os_str()
        || root.canonicalize()? != root
        || &row(path, records)? != item
    {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(())
}

fn remove(item: &RecycledItem) -> io::Result<()> {
    let path = Path::new(&item.now);
    let root = CString::new(
        path.parent()
            .ok_or(io::ErrorKind::InvalidInput)?
            .as_os_str()
            .as_bytes(),
    )?;
    let name = CString::new(
        path.file_name()
            .ok_or(io::ErrorKind::InvalidInput)?
            .as_bytes(),
    )?;
    // SAFETY: both strings live through the synchronous descriptor-relative operation.
    let error =
        unsafe { arke_trash_remove(root.as_ptr(), name.as_ptr(), item.file_id.0, item.file_id.1) };
    if error == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(error))
    }
}

pub(crate) fn run(
    items: &[RecycledItem],
    dest: Option<&Path>,
    purge: Option<&OpProgress>,
) -> Result<OpOutcome, ShellError> {
    run_in(
        &roots(),
        origins::directory().as_deref(),
        items,
        dest,
        purge,
    )
}

fn run_in(
    bins: &[PathBuf],
    records: Option<&Path>,
    items: &[RecycledItem],
    dest: Option<&Path>,
    purge: Option<&OpProgress>,
) -> Result<OpOutcome, ShellError> {
    // Check the entire confirmed selection before modifying the first entry.
    for item in items {
        validate(item, bins, records)?;
        if purge.is_none() {
            let folder = dest.unwrap_or(&item.from);
            if !folder.is_absolute() || bins.iter().any(|bin| folder.starts_with(bin)) {
                return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
            }
        }
    }
    if let Some(progress) = purge {
        progress.set_work_total(items.len() as u64, false);
    }
    let mut failed = Vec::new();
    for item in items {
        if let Some(progress) = purge {
            progress.wait_if_paused();
            if progress.cancel.load(Ordering::Acquire) {
                return if failed.is_empty() {
                    Ok(OpOutcome::Cancelled)
                } else {
                    Err(ShellError::Stopped {
                        partial: None,
                        failed,
                    })
                };
            }
        }
        let path = Path::new(&item.now);
        let target = dest.unwrap_or(&item.from).join(&item.name);
        let result = validate(item, bins, records)
            .map_err(ShellError::from)
            .and_then(|()| {
                if purge.is_some() {
                    remove(item).map_err(Into::into)
                } else {
                    super::file_ops::restore_trashed(path, &target)
                }
            });
        if let Err(error) = result {
            failed.push(ItemFailure::new(
                target,
                FailReason::Other,
                error.to_string(),
            ));
        } else {
            if let Some(dir) = records {
                origins::forget(dir, path);
            }
            if let Some(progress) = purge {
                progress.done.fetch_add(1, Ordering::Relaxed);
            }
        }
        if let Some(progress) = purge {
            progress.add_work_done(1);
        }
    }
    if failed.is_empty() {
        Ok(OpOutcome::Done)
    } else {
        Err(ShellError::Items { failed })
    }
}

#[cfg(test)]
mod tests;
