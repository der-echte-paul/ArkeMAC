// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! PhotoView cache maintenance, added 2027-01-01. The on-disk check is
//! authoritative even after a partial operation or a watcher reporting a
//! file that was merely hidden. Only the original folder is touched.
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use super::Explorer;
use crate::shell::{FileOp, Undo};
use arke_core::thumb_cache::ThumbCache;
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

pub(super) fn after(op: &FileOp) {
    reconcile(crate::media::thumb_cache(), op);
}

fn reconcile(cache: &ThumbCache, op: &FileOp) {
    match op {
        FileOp::Delete { paths, .. } | FileOp::Move { sources: paths, .. } => {
            sources(cache, paths.iter().map(std::path::PathBuf::as_path));
        }
        FileOp::Rename { path, .. } => sources(cache, std::iter::once(path.as_path())),
        FileOp::RenameMany { items } => sources(cache, items.iter().map(|(p, _)| p.as_path())),
        _ => {}
    }
}

pub(super) fn undone(undo: &Undo) {
    let cache = crate::media::thumb_cache();
    match undo {
        Undo::Remove(paths) => sources(cache, paths.iter().map(std::path::PathBuf::as_path)),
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
    fs::rename(&moved.path, dest.path().join("moved.jpg")).unwrap();
    let sources = vec![moved.path.clone(), kept.path.clone()];
    let dest = dest.path().to_owned();
    reconcile(
        &cache,
        &FileOp::Copy {
            sources: sources.clone(),
            dest: dest.clone(),
        },
    );
    assert!(cache.load(&moved, || None).is_some());
    reconcile(&cache, &FileOp::Move { sources, dest });
    assert!(cache.load(&moved, || None).is_none());
    assert!(cache.load(&kept, || None).is_some());
    fs::remove_file(&kept.path).unwrap();
    reconcile(
        &cache,
        &FileOp::Delete {
            paths: vec![kept.path.clone()],
            recycle: true,
        },
    );
    assert!(cache.load(&kept, || None).is_none());
}
