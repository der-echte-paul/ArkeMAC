// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! PhotoView cache maintenance, added 2027-01-01. The on-disk check is
//! authoritative even after a partial operation or a watcher reporting a
//! file that was merely hidden. Existing previews follow confirmed moves.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::Explorer;
use crate::shell::{FileOp, OpOutcome, SettledOp, ShellError, Undo};
use arke_core::thumb_cache::{PhotoMoves, ThumbCache};
use gpui::{AppContext, Context};

pub(super) fn listed(path: &Path, cx: &mut Context<Explorer>) {
    if !cfg!(test) && path.is_absolute() {
        let dir = path.to_owned();
        cx.background_spawn(async move {
            crate::media::thumb_cache().prune_photos(&dir, None);
        })
        .detach();
    }
}

fn relevant(name: &str) -> bool {
    // SQLite's rollback journal disappears at every commit.
    !matches!(
        name,
        ".photoview.db" | ".photoview.db-journal" | ".photoview.db-shm" | ".photoview.db-wal"
    )
}

pub(super) fn changed(dir: &Path, removed: &[Arc<str>], cx: &mut Context<Explorer>) {
    if cfg!(test) || !dir.is_absolute() || !removed.iter().any(|name| relevant(name)) {
        return;
    }
    let dir = dir.to_owned();
    let removed = removed.to_vec();
    cx.background_spawn(async move {
        let names: Vec<_> = removed
            .iter()
            .map(AsRef::as_ref)
            .filter(|s| relevant(s))
            .collect();
        crate::media::thumb_cache().prune_photos(&dir, Some(&names));
    })
    .detach();
}

// On the file-operation worker. The source folder may not be open in any tab.
fn sources<'a>(cache: &ThumbCache, paths: impl Iterator<Item = &'a Path>) {
    let mut groups: HashMap<&Path, Vec<&str>> = HashMap::new();
    for path in paths {
        if path.is_absolute()
            && let Some(parent) = path.parent()
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
            && relevant(name)
        {
            groups.entry(parent).or_default().push(name);
        }
    }
    for (dir, names) in groups {
        cache.prune_photos(dir, Some(&names));
    }
}

pub(super) fn before(plan: &SettledOp) -> Option<PhotoMoves> {
    Some(match &plan.op {
        FileOp::Move { .. } => {
            PhotoMoves::hold(plan.items.iter().map(|item| item.source.as_path()))
        }
        FileOp::Rename { path, .. } => PhotoMoves::hold(std::iter::once(path.as_path())),
        FileOp::RenameMany { items } => PhotoMoves::hold(items.iter().map(|(p, _)| p.as_path())),
        _ => return None,
    })
}

pub(super) fn after(
    held: Option<PhotoMoves>,
    plan: &SettledOp,
    result: &Result<OpOutcome, ShellError>,
    undo: Option<&Undo>,
) {
    reconcile(crate::media::thumb_cache(), held, plan, result, undo);
}

fn reconcile(
    cache: &ThumbCache,
    held: Option<PhotoMoves>,
    plan: &SettledOp,
    result: &Result<OpOutcome, ShellError>,
    undo: Option<&Undo>,
) {
    if let FileOp::Delete { paths, .. } = &plan.op {
        sources(cache, paths.iter().map(PathBuf::as_path));
    }
    // Use the very same actual names as tags, including partial results,
    // individually resolved name conflicts and merged subfolders.
    if held.is_some()
        && let Some(crate::tags::Went::Moved(pairs)) =
            crate::tags::went(plan, result, undo, |_| Vec::new())
    {
        cache.move_photos(&pairs);
    }
    drop(held);
    match &plan.op {
        FileOp::Move { .. } => sources(cache, plan.items.iter().map(|i| i.source.as_path())),
        FileOp::Rename { path, .. } => sources(cache, std::iter::once(path.as_path())),
        FileOp::RenameMany { items } => sources(cache, items.iter().map(|(p, _)| p.as_path())),
        _ => {}
    }
}

pub(super) fn undone(held: PhotoMoves, undo: &Undo, result: &Result<OpOutcome, ShellError>) {
    reconcile_undo(crate::media::thumb_cache(), held, undo, result);
}

fn reconcile_undo(
    cache: &ThumbCache,
    held: PhotoMoves,
    undo: &Undo,
    result: &Result<OpOutcome, ShellError>,
) {
    if let Undo::PutBack(items) = undo
        && matches!(result, Ok(OpOutcome::Done) | Err(ShellError::Items { .. }))
    {
        let pairs = items
            .iter()
            .filter_map(|item| {
                let from = PathBuf::from(&item.now);
                let to = item.parent.join(&item.name);
                if let Err(ShellError::Items { failed }) = result
                    && failed.iter().any(|f| f.path == from || f.path == to)
                {
                    return None;
                }
                Some((from, to))
            })
            .collect::<Vec<_>>();
        cache.move_photos(&pairs);
    }
    drop(held);
    match undo {
        Undo::Remove(paths) => sources(cache, paths.iter().map(PathBuf::as_path)),
        Undo::PutBack(items) => sources(cache, items.iter().map(|item| Path::new(&item.now))),
    }
}

#[test]
fn move_only_purges_missing_sources_and_copy_does_not_purge() {
    use arke_core::thumb_cache::ThumbKey;
    use arke_core::thumbs::Thumbnail;
    use std::fs;

    let cache = ThumbCache::photo_folders(0);
    let album = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let make = |name| {
        let path = album.path().join(name);
        fs::write(&path, b"photo").unwrap();
        let key = ThumbKey {
            modified: fs::metadata(&path).unwrap().modified().ok(),
            path,
            size: 5,
            px: 192,
        };
        cache
            .load(&key, || {
                Some(Thumbnail {
                    width: 1,
                    height: 1,
                    rgba: vec![0, 0, 0, 255],
                })
            })
            .unwrap();
        key
    };
    let moved = make("moved.jpg");
    let kept = make("skipped.png");
    let sources = vec![moved.path.clone(), kept.path.clone()];
    let copy = SettledOp::unchecked(FileOp::Copy {
        sources: sources.clone(),
        dest: dest.path().to_owned(),
    });
    let mut op = SettledOp::unchecked(FileOp::Move {
        sources,
        dest: dest.path().to_owned(),
    });
    op.items[0].landing = crate::shell::Landing::Renamed("real-name.jpg".into());
    let held = before(&op);
    let new_path = dest.path().join("real-name.jpg");
    fs::rename(&moved.path, &new_path).unwrap();
    // Simulate the watcher racing the copy engine and an unrelated copy.
    cache.prune_photos(album.path(), Some(&["moved.jpg"]));
    reconcile(&cache, before(&copy), &copy, &Ok(OpOutcome::Done), None);
    assert!(cache.load(&moved, || None).is_some());
    let undo = Undo::PutBack(vec![crate::shell::PutBack {
        now: new_path.to_str().unwrap().into(),
        parent: album.path().to_owned(),
        name: "moved.jpg".into(),
    }]);
    reconcile(&cache, held, &op, &Ok(OpOutcome::Cancelled), Some(&undo));
    assert!(cache.load(&moved, || None).is_none());
    assert!(cache.load(&kept, || None).is_some());
    let new = ThumbKey {
        path: new_path,
        ..moved
    };
    assert!(ThumbCache::photo_folders(0).load(&new, || None).is_some());
    fs::remove_file(&kept.path).unwrap();
    let delete = SettledOp::plain(FileOp::Delete {
        paths: vec![kept.path.clone()],
        recycle: true,
    });
    reconcile(&cache, before(&delete), &delete, &Ok(OpOutcome::Done), None);
    assert!(cache.load(&kept, || None).is_none());
}

#[cfg(target_os = "macos")]
#[test]
fn native_rename_move_and_undo_reuse_the_preview_without_a_decoder() {
    use crate::platform::SystemShell;
    use crate::shell::Shell;
    use arke_core::thumb_cache::ThumbKey;
    use arke_core::thumbs::Thumbnail;
    use std::fs;

    let cache = ThumbCache::photo_folders(0);
    let album = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let original = album.path().join("old.dng");
    let renamed = album.path().join("new.dng");
    let moved = dest.path().join("new.dng");
    fs::write(&original, b"not a decodable original").unwrap();
    let key = |path: &Path| {
        let info = path.metadata().unwrap();
        ThumbKey {
            modified: info.modified().ok(),
            path: path.to_owned(),
            size: info.len(),
            px: 192,
        }
    };
    cache
        .load(&key(&original), || {
            Some(Thumbnail {
                width: 2,
                height: 1,
                rgba: vec![1, 2, 3, 100, 4, 5, 6, 150],
            })
        })
        .unwrap();
    let check = |path: &Path| {
        let thumb = ThumbCache::photo_folders(0)
            .load(&key(path), || None)
            .unwrap();
        assert_eq!(thumb.rgba, [1, 2, 3, 100, 4, 5, 6, 150]);
    };
    let run = |op| {
        let plan = SettledOp::unchecked(op);
        let held = before(&plan);
        let (status, undo) = SystemShell.file_op_undoable(&plan.op, None);
        reconcile(&cache, held, &plan, &status, undo.as_ref());
        assert_eq!(status.unwrap(), OpOutcome::Done);
        undo.unwrap()
    };
    let back = |path: &Path, undo: Undo| {
        let held = PhotoMoves::hold(std::iter::once(path));
        let status = SystemShell.undo(&undo, None);
        reconcile_undo(&cache, held, &undo, &status);
        assert_eq!(status.unwrap(), OpOutcome::Done);
    };

    let rename = run(FileOp::Rename {
        path: original.clone(),
        new_name: "new.dng".into(),
    });
    check(&renamed);
    let transfer = run(FileOp::Move {
        sources: vec![renamed.clone()],
        dest: dest.path().to_owned(),
    });
    check(&moved);
    back(&moved, transfer);
    check(&renamed);
    back(&renamed, rename);
    check(&original);
}
