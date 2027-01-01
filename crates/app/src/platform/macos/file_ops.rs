//! Native copies preserve macOS metadata. FileManager refuses existing destinations.
//! Never fall back to permanent deletion when the system trash is unavailable.
mod authorization;
use authorization::Session;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use crate::shell::{
    FileOp, ItemFailure, Landing, OpOutcome, OpProgress, PutBack, SettledOp, ShellError, Undo,
};
use arke_core::failure::FailReason;
use objc2::rc::{Retained, autoreleasepool};
use objc2_foundation::{NSError, NSFileManager, NSURL};

fn invalid() -> ShellError {
    io::Error::from(io::ErrorKind::InvalidInput).into()
}
fn url(path: &Path) -> Result<Retained<NSURL>, ShellError> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(invalid());
    }
    NSURL::from_file_path(path).ok_or_else(invalid)
}
fn error(e: Retained<NSError>) -> ShellError {
    let kind = native_error_kind(&e.domain().to_string(), e.code());
    io::Error::new(kind, e.localizedDescription().to_string()).into()
}

fn native_error_kind(domain: &str, code: isize) -> io::ErrorKind {
    match (domain, code) {
        // NSFileReadNoPermissionError / NSFileWriteNoPermissionError and EPERM / EACCES.
        ("NSCocoaErrorDomain", 257 | 513) | ("NSPOSIXErrorDomain", 1 | 13) => {
            io::ErrorKind::PermissionDenied
        }
        _ => io::ErrorKind::Other,
    }
}
fn child(parent: &Path, name: &str) -> Result<PathBuf, ShellError> {
    if Path::new(name).file_name() != Some(name.as_ref()) {
        return Err(invalid());
    }
    Ok(parent.join(name))
}
fn back(source: &Path, now: &Path) -> Result<PutBack, ShellError> {
    Ok(PutBack {
        parent: source.parent().ok_or_else(invalid)?.to_owned(),
        name: source
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(invalid)?
            .to_owned(),
        now: now.to_str().ok_or_else(invalid)?.to_owned(),
    })
}
fn transfer(
    session: &mut Session,
    source: &Path,
    target: &Path,
    moving: bool,
) -> Result<(), ShellError> {
    let manager = NSFileManager::defaultManager();
    let from = url(source)?;
    let to = url(target)?;
    if fs::symlink_metadata(source)?.is_dir() {
        let parent = target.parent().ok_or_else(invalid)?.canonicalize()?;
        if parent.starts_with(source.canonicalize()?) {
            return Err(io::Error::other(t!("fail.into_itself").into_owned()).into());
        }
    }
    let status = if moving {
        manager.moveItemAtURL_toURL_error(&from, &to)
    } else {
        manager.copyItemAtURL_toURL_error(&from, &to)
    }
    .map_err(error);
    authorization::retry(status, &[source, target], || {
        session.transfer(source, target, moving)
    })
}

fn create(session: &mut Session, target: &Path, folder: bool) -> Result<(), ShellError> {
    let status = if folder {
        fs::create_dir(target)
    } else {
        fs::File::create_new(target).map(drop)
    };
    authorization::retry(status.map_err(Into::into), &[target], || {
        session.create(target, folder)
    })
}

fn restore_parent(session: &mut Session, parent: &Path) -> Result<(), ShellError> {
    if let Err(e) = fs::create_dir_all(parent) {
        if e.kind() != io::ErrorKind::PermissionDenied {
            return Err(e.into());
        }
        let mut missing = Vec::new();
        for dir in parent.ancestors() {
            if dir.try_exists()? {
                break;
            }
            missing.push(dir);
        }
        for dir in missing.into_iter().rev() {
            create(session, dir, true)?;
        }
    }
    Ok(())
}

// Restore without elevation or overwrite. FileManager also handles cross-volume moves.
pub(super) fn restore_trashed(source: &Path, target: &Path) -> Result<(), ShellError> {
    let parent = target.parent().ok_or_else(invalid)?;
    fs::create_dir_all(parent)?;
    if fs::symlink_metadata(source)?.is_dir()
        && parent.canonicalize()?.starts_with(source.canonicalize()?)
    {
        return Err(invalid());
    }
    autoreleasepool(|_| {
        NSFileManager::defaultManager()
            .moveItemAtURL_toURL_error(&*url(source)?, &*url(target)?)
            .map_err(error)
    })
}

fn native_trash(path: &Path) -> Result<Option<PathBuf>, ShellError> {
    let mut result = None;
    let status = NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&*url(path)?, Some(&mut result))
        .map_err(error);
    status.map(|()| result.and_then(|url| url.to_file_path()))
}

// A successful reply can leave protected items in place. Check the directory
// entry itself, even for broken links. Privacy settings may hide the Trash URL.
fn verify_trash(source: &Path) -> io::Result<()> {
    match fs::symlink_metadata(source) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::other(t!("fail.not_moved").into_owned())),
    }
}

fn trash(path: &Path) -> Result<Option<PathBuf>, ShellError> {
    let now = authorization::retry(native_trash(path), &[path], || {
        Ok(authorization::trash(&[path])?.pop().flatten())
    })?;
    verify_trash(path)?;
    Ok(now)
}

fn trash_selection<'a>(
    paths: impl Iterator<Item = &'a PathBuf>,
    progress: &OpProgress,
    mut completed: impl FnMut(&Path, Option<PathBuf>) -> Result<(), ShellError>,
    mut attempt: impl FnMut(&Path) -> Result<Option<PathBuf>, ShellError>,
    finder: impl FnOnce(&[&Path]) -> Result<Vec<Option<PathBuf>>, ShellError>,
) -> Result<OpOutcome, ShellError> {
    let mut failed = Vec::new();
    let mut completed = |source: &Path, now: Option<PathBuf>, failed: &mut Vec<ItemFailure>| {
        if let Err(e) = verify_trash(source) {
            failed.push(ItemFailure::new(
                source.to_owned(),
                FailReason::Other,
                e.to_string(),
            ));
            return Ok(());
        }
        if let Some(path) = &now {
            super::trash::remember(source, path);
        }
        completed(source, now)
    };
    let mut denied = Vec::new();
    let cancelled = || {
        progress.wait_if_paused();
        progress.cancel.load(Ordering::Acquire)
    };
    for path in paths {
        if cancelled() {
            return Ok(OpOutcome::Cancelled);
        }
        // Finder cannot authorize changes to a read-only volume. Check the
        // parent so a link to a system app on another volume stays removable.
        if path.parent().is_some_and(super::native::read_only_volume) {
            failed.push(ItemFailure::new(
                path.clone(),
                FailReason::ReadOnly,
                String::new(),
            ));
            continue;
        }
        let result = authorization::retry(attempt(path).map(Some), &[path], || Ok(None))?;
        match result {
            Some(now) => completed(path, now, &mut failed)?,
            None => denied.push(path.as_path()),
        }
    }
    if !denied.is_empty() {
        if cancelled() {
            return Ok(OpOutcome::Cancelled);
        }
        let mut destinations = finder(&denied)?.into_iter();
        for path in denied {
            completed(path, destinations.next().flatten(), &mut failed)?;
        }
    }
    if failed.is_empty() {
        Ok(OpOutcome::Done)
    } else {
        Err(ShellError::Items { failed })
    }
}

fn duplicate(source: &Path) -> Result<PathBuf, ShellError> {
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(invalid)?;
    let ext = source
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for n in 2..=10000 {
        let path = source.with_file_name(format!("{stem} {n}{ext}"));
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(path),
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists).into())
}

struct Batch<'a> {
    session: Session,
    progress: &'a OpProgress,
    removed: Vec<PathBuf>,
    moved: Vec<PutBack>,
}
impl Batch<'_> {
    fn step(&self) -> bool {
        self.progress.wait_if_paused();
        !self.progress.cancel.load(Ordering::Acquire)
    }
    fn done(&self) {
        self.progress.add_work_done(1);
        self.progress.done.fetch_add(1, Ordering::Relaxed);
    }
    fn rename(&mut self, source: &Path, name: &str) -> Result<(), ShellError> {
        let target = child(source.parent().ok_or_else(invalid)?, name)?;
        if source != target {
            let item = back(source, &target)?;
            transfer(&mut self.session, source, &target, true)?;
            self.moved.push(item);
        }
        self.done();
        Ok(())
    }
    fn run(&mut self, plan: &SettledOp) -> Result<OpOutcome, ShellError> {
        if !self.step() {
            return Ok(OpOutcome::Cancelled);
        }
        let total = match &plan.op {
            FileOp::Copy { .. } | FileOp::Move { .. } => plan.items.len(),
            FileOp::RenameMany { items } => items.len(),
            FileOp::Delete { paths, .. } => paths.len(),
            _ => 1,
        };
        self.session.count = total;
        self.progress.set_work_total(total as u64, false);
        match &plan.op {
            FileOp::Copy { .. } | FileOp::Move { .. } => {
                for item in &plan.items {
                    if !self.step() {
                        return Ok(OpOutcome::Cancelled);
                    }
                    let src = &item.source;
                    let dest = match &item.landing {
                        Landing::Duplicate if !plan.is_move() => duplicate(src)?,
                        Landing::Renamed(name) => child(&item.folder, name)?,
                        _ => item.target().ok_or_else(invalid)?,
                    };
                    let undo = plan.is_move().then(|| back(src, &dest)).transpose()?;
                    let mut previous = None;
                    if item.landing == Landing::Replaces {
                        let meta = fs::symlink_metadata(&dest)?;
                        let found = arke_platform::types::Found {
                            is_dir: meta.is_dir(),
                            size: meta.len(),
                            modified: meta.modified().ok(),
                        };
                        if src == &dest
                            || !meta.is_file()
                            || !plan
                                .replaced
                                .iter()
                                .any(|seen| seen.path == dest && seen.is(&found))
                        {
                            return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
                        }
                        previous = trash(&dest)?;
                    }
                    if let Err(e) = transfer(&mut self.session, src, &dest, plan.is_move()) {
                        if let Some(old) = previous {
                            transfer(&mut self.session, &old, &dest, true)?;
                        }
                        return Err(e);
                    }
                    if let Some(undo) = undo {
                        self.moved.push(undo)
                    } else {
                        self.removed.push(dest)
                    }
                    self.done();
                }
                if plan.is_move() {
                    for empty in &plan.emptied {
                        // Only empty merge sources may disappear. A skipped item keeps its parent.
                        let _ = fs::remove_dir(empty);
                    }
                }
            }
            FileOp::Rename { path, new_name } => self.rename(path, new_name)?,
            FileOp::RenameMany { items } => {
                for (path, name) in items {
                    if !self.step() {
                        return Ok(OpOutcome::Cancelled);
                    }
                    self.rename(path, name)?;
                }
            }
            FileOp::Delete {
                paths,
                recycle: true,
            } => {
                return trash_selection(
                    paths.iter(),
                    self.progress,
                    |path, now| {
                        if let Some(now) = now {
                            self.moved.push(back(path, &now)?);
                        }
                        self.done();
                        Ok(())
                    },
                    native_trash,
                    authorization::trash,
                );
            }
            FileOp::Delete { recycle: false, .. } => return Err(ShellError::Unsupported),
            FileOp::NewFolder { parent, name } | FileOp::NewFile { parent, name } => {
                let target = child(parent, name)?;
                create(
                    &mut self.session,
                    &target,
                    matches!(plan.op, FileOp::NewFolder { .. }),
                )?;
                self.removed.push(target);
                self.done();
            }
        }
        Ok(OpOutcome::Done)
    }
}
fn outcome(result: Result<OpOutcome, ShellError>) -> Result<OpOutcome, ShellError> {
    match result {
        Err(ShellError::Io(e)) if e.kind() == io::ErrorKind::Interrupted => {
            Ok(OpOutcome::Cancelled)
        }
        other => other,
    }
}

pub(crate) fn run(
    plan: &SettledOp,
    progress: &OpProgress,
) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
    autoreleasepool(|_| {
        let mut batch = Batch {
            session: Session::default(),
            progress,
            removed: vec![],
            moved: vec![],
        };
        let result = outcome(batch.run(plan));
        let undo = if batch.moved.is_empty() {
            Undo::Remove(batch.removed)
        } else {
            Undo::PutBack(batch.moved)
        };
        (result, (!undo.is_empty()).then_some(undo))
    })
}
pub(crate) fn undo(undo: &Undo, progress: &OpProgress) -> Result<OpOutcome, ShellError> {
    outcome(autoreleasepool(|_| {
        let items = match undo {
            Undo::Remove(paths) => {
                return trash_selection(
                    paths.iter().rev(),
                    progress,
                    |_, _| {
                        progress.done.fetch_add(1, Ordering::Relaxed);
                        Ok(())
                    },
                    native_trash,
                    authorization::trash,
                );
            }
            Undo::PutBack(items) => items,
        };
        let mut session = Session::default();
        session.count = items.len();
        for item in items.iter().rev() {
            progress.wait_if_paused();
            if progress.cancel.load(Ordering::Acquire) {
                return Ok(OpOutcome::Cancelled);
            }
            let target = child(&item.parent, &item.name)?;
            // A merged move may have removed the now-empty source directories.
            restore_parent(&mut session, &item.parent)?;
            transfer(&mut session, Path::new(&item.now), &target, true)?;
            progress.done.fetch_add(1, Ordering::Relaxed);
        }
        Ok(OpOutcome::Done)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::SystemShell;
    use crate::shell::Shell;

    #[test]
    fn permission_errors_require_matching_domain_and_code() {
        for (domain, code) in [
            ("NSCocoaErrorDomain", 257),
            ("NSCocoaErrorDomain", 513),
            ("NSPOSIXErrorDomain", 1),
            ("NSPOSIXErrorDomain", 13),
        ] {
            assert_eq!(
                native_error_kind(domain, code),
                io::ErrorKind::PermissionDenied
            );
        }
        for code in [1, 13, 260, 516, 642, 3072] {
            assert_eq!(
                native_error_kind("NSCocoaErrorDomain", code),
                io::ErrorKind::Other
            );
        }
    }

    #[test]
    fn one_finder_request_for_only_the_denied_items() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["first", "normal", "last"].map(|p| tmp.path().join(p));
        let mut completed = Vec::new();
        let status = trash_selection(
            paths.iter(),
            &OpProgress::default(),
            |path, now| {
                completed.push((path.to_owned(), now));
                Ok(())
            },
            |path| {
                if path == paths[1] {
                    Ok(None)
                } else {
                    Err(io::Error::from(io::ErrorKind::PermissionDenied).into())
                }
            },
            |batch| {
                assert_eq!(batch, [&paths[0], &paths[2]]);
                Ok(vec![Some("/Trash/first".into()), None])
            },
        )
        .unwrap();
        assert_eq!(status, OpOutcome::Done);
        assert_eq!(
            completed,
            [
                (paths[1].clone(), None),
                (paths[0].clone(), Some("/Trash/first".into())),
                (paths[2].clone(), None)
            ]
        );
    }

    #[test]
    fn trash_rejects_an_unchanged_source_even_with_a_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("Image Capture.app");
        fs::create_dir(&app).unwrap();
        let result = trash_selection(
            std::iter::once(&app),
            &OpProgress::default(),
            |_, _| panic!("unchanged source must not get progress or undo"),
            |_| Ok(Some(tmp.path().join("Trash/Image Capture.app"))),
            |_| panic!("no authorization needed"),
        );
        assert!(matches!(result, Err(ShellError::Items { failed })
            if failed.len() == 1 && failed[0].path == app));
    }

    #[test]
    fn finder_can_skip_an_item_and_hide_a_successful_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["kept", "moved"].map(|p| tmp.path().join(p));
        for path in &paths {
            fs::write(path, "test").unwrap();
        }
        let mut completed = Vec::new();
        let result = trash_selection(
            paths.iter(),
            &OpProgress::default(),
            |path, now| {
                completed.push((path.to_owned(), now));
                Ok(())
            },
            |_| Err(io::Error::from(io::ErrorKind::PermissionDenied).into()),
            |batch| {
                fs::rename(batch[1], tmp.path().join("in trash"))?;
                Ok(vec![None, None])
            },
        );
        assert!(matches!(result, Err(ShellError::Items { failed })
            if failed.len() == 1 && failed[0].path == paths[0]));
        assert_eq!(completed, [(paths[1].clone(), None)]);
    }

    #[test]
    fn trash_skips_read_only_system_apps_before_contacting_finder() {
        let app = PathBuf::from("/System/Applications/Image Capture.app");
        let result = trash_selection(
            std::iter::once(&app),
            &OpProgress::default(),
            |_, _| panic!("read-only item cannot have moved"),
            |_| panic!("no native trash request on a read-only volume"),
            |_| panic!("no Finder request on a read-only volume"),
        );
        assert!(matches!(result, Err(ShellError::Items { failed })
            if failed.len() == 1 && failed[0].path == app
                && failed[0].reason == FailReason::ReadOnly));
    }

    fn perform(op: FileOp) -> Undo {
        let (status, undo) = SystemShell.file_op_undoable(&op, None);
        assert_eq!(status.unwrap(), OpOutcome::Done);
        undo.unwrap()
    }
    #[test]
    fn copy_move_rename_and_undo() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("Quelle");
        let dest = tmp.path().join("Ziel");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&dest).unwrap();
        fs::write(source.join("a.txt"), "abc").unwrap();
        std::os::unix::fs::symlink("a.txt", source.join("link")).unwrap();
        perform(FileOp::Copy {
            sources: vec![source.clone()],
            dest: dest.clone(),
        });
        let copied = dest.join("Quelle");
        assert_eq!(
            fs::read_link(copied.join("link")).unwrap(),
            Path::new("a.txt")
        );
        let renamed = perform(FileOp::Rename {
            path: copied.clone(),
            new_name: "Andere".into(),
        });
        assert!(dest.join("Andere/a.txt").exists());
        SystemShell.undo(&renamed, None).unwrap();
        let moved = perform(FileOp::Move {
            sources: vec![copied.join("a.txt")],
            dest: tmp.path().to_owned(),
        });
        assert!(!copied.join("a.txt").exists());
        assert_eq!(fs::read(tmp.path().join("a.txt")).unwrap(), b"abc");
        SystemShell.undo(&moved, None).unwrap();
        assert_eq!(fs::read(copied.join("a.txt")).unwrap(), b"abc");
        perform(FileOp::Copy {
            sources: vec![source.join("a.txt")],
            dest: source.clone(),
        });
        assert_eq!(fs::read(source.join("a 2.txt")).unwrap(), b"abc");
    }
    #[test]
    fn refuse_overwrite_recursion_and_cancellation() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("x"), "first").unwrap();
        fs::write(tmp.path().join("x"), "other").unwrap();
        for op in [
            FileOp::Move {
                sources: vec![source.join("x")],
                dest: tmp.path().to_owned(),
            },
            FileOp::Copy {
                sources: vec![source.clone()],
                dest: source.clone(),
            },
            FileOp::Rename {
                path: source.join("x"),
                new_name: "../oops".into(),
            },
            FileOp::Delete {
                paths: vec![source.clone()],
                recycle: false,
            },
        ] {
            assert!(SystemShell.file_op(&op, None).is_err());
        }
        let progress = OpProgress::default();
        progress.request_cancel();
        let plan = SettledOp::plain(FileOp::Rename {
            path: source.join("x"),
            new_name: "y".into(),
        });
        assert_eq!(run(&plan, &progress).0.unwrap(), OpOutcome::Cancelled);
        assert_eq!(fs::read(source.join("x")).unwrap(), b"first");
        assert_eq!(fs::read(tmp.path().join("x")).unwrap(), b"other");
    }
    #[test]
    #[ignore = "requires interactive macOS authorization for a temporary read-only folder"]
    fn authorized_create_and_rename() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("Protected");
        fs::create_dir(&parent).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o555)).unwrap();
        let file = parent.join("Arke ' test");
        let result = SystemShell.file_op(
            &FileOp::NewFile {
                parent: parent.clone(),
                name: "Arke ' test".into(),
            },
            None,
        );
        // Restore permissions even if authorization was cancelled.
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(result.unwrap(), OpOutcome::Done);
        fs::write(&file, "user writable").unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o555)).unwrap();
        let result = SystemShell.file_op_undoable(
            &FileOp::Rename {
                path: file.clone(),
                new_name: "renamed".into(),
            },
            None,
        );
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(result.0.unwrap(), OpOutcome::Done);
        SystemShell.undo(&result.1.unwrap(), None).unwrap();
        assert_eq!(fs::read(file).unwrap(), b"user writable");
    }

    #[test]
    #[ignore = "moves a temporary test file to the actual macOS Trash and restores it"]
    fn trash_and_restore() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("Arke-Trash-Test.txt");
        fs::write(&file, "trash test").unwrap();
        let restore = perform(FileOp::Delete {
            paths: vec![file.clone()],
            recycle: true,
        });
        assert!(!file.exists());
        SystemShell.undo(&restore, None).unwrap();
        assert_eq!(fs::read(file).unwrap(), b"trash test");
    }
}
