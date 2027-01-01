// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Exercise the real conflict scanner with PhotoView databases at multiple depths.
use super::*;
use crate::explorer::conflicts::{Choice, scan, settle};
use arke_core::RealFs;
use arke_core::thumb_cache::ThumbKey;
use arke_core::thumbs::Thumbnail;
use std::fs;
use std::sync::atomic::AtomicBool;

fn key(path: &Path) -> ThumbKey {
    let info = path.metadata().unwrap();
    ThumbKey {
        modified: info.modified().ok(),
        path: path.to_owned(),
        size: info.len(),
        px: 192,
    }
}

fn seed(path: &Path, marker: u8) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, [marker]).unwrap();
    ThumbCache::photo_folders(0)
        .load(&key(path), || {
            Some(Thumbnail {
                width: 1,
                height: 1,
                rgba: vec![marker, 2, 3, 100],
            })
        })
        .unwrap();
}

fn check(path: &Path, marker: u8) {
    // Open a new cache with no decoder. A hit can only come from the database.
    let thumb = ThumbCache::photo_folders(0)
        .load(&key(path), || None)
        .unwrap_or_else(|| panic!("no cached preview for {}", path.display()));
    assert_eq!(thumb.rgba, [marker, 2, 3, 100]);
}

fn plan_for(from: &Path, to: &Path, moving: bool, choices: &[(&str, Choice)]) -> SettledOp {
    let sources = vec![from.to_owned()];
    let dest = to.parent().unwrap().to_owned();
    let op = if moving {
        FileOp::Move { sources, dest }
    } else {
        FileOp::Copy { sources, dest }
    };
    let scan = scan(&RealFs, &op, &AtomicBool::new(false)).unwrap();
    assert!(scan.merges);
    assert_eq!(scan.conflicts.len(), choices.len(), "{:?}", scan.conflicts);
    let answers = scan
        .conflicts
        .iter()
        .map(|c| {
            choices
                .iter()
                .find(|(name, _)| c.source.ends_with(name))
                .unwrap()
                .1
        })
        .collect::<Vec<_>>();
    settle(&scan, &answers).unwrap()
}

#[cfg(target_os = "macos")]
fn perform(plan: &SettledOp) {
    use crate::platform::SystemShell;
    use crate::shell::Shell;
    let cache = ThumbCache::photo_folders(0);
    let held = before(plan);
    let (result, undo) = SystemShell.file_op_settled(plan, None, &Arc::default());
    assert!(matches!(result, Ok(OpOutcome::Done)), "{result:?}");
    reconcile(&cache, held, plan, &result, undo.as_ref());
    if !plan.is_move() {
        copied(&cache, plan, &result, undo.as_ref());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn nested_copy_and_move_preserve_both_albums_and_skip_conflicts() {
    for moving in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let from = tmp.path().join("source/Album");
        let to = tmp.path().join("target/Album");
        for (dir, offset) in [(&from, 0), (&to, 10)] {
            seed(&dir.join("both.jpg"), offset + 1);
            seed(&dir.join("2026/May/skip.dng"), offset + 2);
            seed(&dir.join("2026/May/both.jpg"), offset + 3);
        }
        seed(&from.join("2026/May/new.jpg"), 4);
        seed(&to.join("2026/May/existing.jpg"), 14);
        seed(&from.join("2026/June/new.dng"), 5);
        fs::create_dir_all(to.join("2026/June")).unwrap();
        let plan = plan_for(
            &from,
            &to,
            moving,
            &[
                ("2026/May/both.jpg", Choice::KeepBoth),
                ("both.jpg", Choice::KeepBoth),
                ("skip.dng", Choice::Skip),
            ],
        );
        assert_eq!(plan.items.len(), 4);
        perform(&plan);
        check(&to.join("both.jpg"), 11);
        check(&to.join("2026/May/skip.dng"), 12);
        check(&from.join("2026/May/skip.dng"), 2);
        check(&to.join("2026/May/both.jpg"), 13);
        check(&to.join("2026/May/existing.jpg"), 14);
        for item in &plan.items {
            let target = item.target().unwrap();
            let marker = fs::read(&target).unwrap()[0];
            check(&target, marker);
            if moving {
                assert!(!item.source.exists());
            } else {
                check(&item.source, marker);
            }
        }
        assert_eq!(from.join("2026/June").exists(), !moving);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn move_removes_only_empty_cache_folders_bottom_up() {
    let tmp = tempfile::tempdir().unwrap();
    let from = tmp.path().join("source/Album");
    let to = tmp.path().join("target/Album");
    seed(&from.join("year/month/in.jpg"), 1);
    seed(&to.join("year/month/out.jpg"), 2);
    let plan = plan_for(&from, &to, true, &[]);
    assert_eq!(plan.items.len(), 1);
    perform(&plan);
    assert!(!from.exists());
    check(&to.join("year/month/in.jpg"), 1);
    check(&to.join("year/month/out.jpg"), 2);
}

#[test]
fn foreign_database_and_explicit_cache_selection_remain_normal_conflicts() {
    let tmp = tempfile::tempdir().unwrap();
    let from = tmp.path().join("source/Album");
    let to = tmp.path().join("target/Album");
    fs::create_dir_all(&from).unwrap();
    fs::write(from.join(".photoview.db"), b"unrelated file").unwrap();
    seed(&to.join("existing.jpg"), 2);
    let plan = plan_for(&from, &to, true, &[(".photoview.db", Choice::KeepBoth)]);
    assert_eq!(plan.items.len(), 1);
    ThumbCache::photo_folders(0).finish_photo_merges(&plan.emptied);
    assert_eq!(
        fs::read(from.join(".photoview.db")).unwrap(),
        b"unrelated file"
    );
    let op = FileOp::Copy {
        sources: vec![to.join(".photoview.db")],
        dest: from,
    };
    let scan = scan(&RealFs, &op, &AtomicBool::new(false)).unwrap();
    assert_eq!(scan.conflicts.len(), 1);
}

#[test]
fn replacing_a_photo_without_preview_clears_a_matching_old_stamp() {
    let tmp = tempfile::tempdir().unwrap();
    let from = tmp.path().join("source/Album");
    let to = tmp.path().join("target/Album");
    let target = to.join("same.jpg");
    seed(&target, 1);
    seed(&from.join("new.jpg"), 2);
    let source = from.join("same.jpg");
    fs::hard_link(&target, &source).unwrap();
    let plan = plan_for(&from, &to, false, &[("same.jpg", Choice::Replace)]);
    let cache = ThumbCache::photo_folders(0);
    copied(&cache, &plan, &Ok(OpOutcome::Cancelled), None);
    check(&target, 1);
    // Simulate an elevated operation reporting success without an undo record.
    copied(&cache, &plan, &Ok(OpOutcome::Done), None);
    assert!(cache.load(&key(&target), || None).is_none());

    // A confirmed replacement with a preview must win, even at the same stamp.
    seed(&target, 7);
    seed(&source, 9);
    copied(&cache, &plan, &Ok(OpOutcome::Done), None);
    check(&target, 9);
    check(&source, 9);
}
