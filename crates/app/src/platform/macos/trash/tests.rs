use super::*;
use std::os::unix::fs::symlink;

fn temp() -> tempfile::TempDir {
    // Match the system's canonical paths even when TMPDIR begins with /var.
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}

#[test]
fn original_name_survives_a_collision_and_restore_never_replaces() {
    let bin = temp();
    let state = temp();
    let dest = temp();
    let parent = dest.path().join("before");
    let source = parent.join("note.txt");
    let file = bin.path().join("note 2.txt");
    fs::write(&file, "old").unwrap();
    let records = Some(state.path());
    origins::save(state.path(), &source, &file).unwrap();
    let item = row(&file, records).unwrap();
    assert_eq!(item.name, "note.txt");
    assert_eq!(item.from, parent);
    let bins = &[bin.path().to_owned()];
    fs::create_dir(&parent).unwrap();
    fs::write(&source, "new").unwrap();
    let restore = || run_in(bins, records, std::slice::from_ref(&item), None, None);
    assert!(restore().is_err());
    assert_eq!(fs::read_to_string(&source).unwrap(), "new");
    fs::remove_file(&source).unwrap();
    fs::remove_dir(&parent).unwrap();
    assert_eq!(restore().unwrap(), OpOutcome::Done);
    assert_eq!(fs::read_to_string(&source).unwrap(), "old");
    assert!(!file.exists());
    assert_eq!(fs::read_dir(state.path()).unwrap().count(), 0);
}

#[test]
fn list_merges_bins_and_unknown_origins_require_an_explicit_destination() {
    let home = temp();
    let volume = temp();
    let target = temp();
    let bins = &[home.path().to_owned(), volume.path().to_owned()];
    fs::write(home.path().join(".DS_Store"), "metadata").unwrap();
    fs::write(home.path().join(".secret"), "a").unwrap();
    fs::write(volume.path().join("note"), "b").unwrap();
    let mut items = Vec::new();
    assert_eq!(
        list_in(bins, None, &mut |batch| {
            items.extend(batch);
            true
        })
        .unwrap(),
        0
    );
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|i| i.from.as_os_str().is_empty()));
    assert!(run_in(bins, None, &items, None, None).is_err());
    run_in(bins, None, &items, Some(target.path()), None).unwrap();
    assert!(target.path().join(".secret").exists());
    assert!(target.path().join("note").exists());
    assert!(home.path().join(".DS_Store").exists());
}

#[test]
fn invalid_or_replaced_item_blocks_the_entire_purge() {
    let bin = temp();
    let other = temp();
    let good = bin.path().join("keep");
    let file = bin.path().join("reused");
    let outside = other.path().join("outside");
    for path in [&good, &file, &outside] {
        fs::write(path, "a").unwrap();
    }
    let old = row(&file, None).unwrap();
    fs::rename(&file, bin.path().join("old")).unwrap();
    fs::write(&file, "a").unwrap();
    let mut traversal = row(&outside, None).unwrap();
    traversal.now = bin
        .path()
        .join("..")
        .join(other.path().file_name().unwrap())
        .join("outside")
        .display()
        .to_string();
    for invalid in [old, traversal, row(&outside, None).unwrap()] {
        let items = [row(&good, None).unwrap(), invalid];
        assert!(
            run_in(
                &[bin.path().to_owned()],
                None,
                &items,
                None,
                Some(&OpProgress::default())
            )
            .is_err()
        );
    }
    assert!(good.exists() && file.exists() && outside.exists());
}

#[test]
fn purge_honors_cancel_and_does_not_follow_links() {
    let bin = temp();
    let target = temp();
    let folder = bin.path().join("folder");
    let link = bin.path().join("link");
    let keep = target.path().join("keep");
    fs::write(&keep, "safe").unwrap();
    fs::create_dir(&folder).unwrap();
    symlink(target.path(), folder.join("nested")).unwrap();
    symlink(target.path(), &link).unwrap();
    let items = [row(&folder, None).unwrap(), row(&link, None).unwrap()];
    let progress = OpProgress::default();
    let purge = || {
        run_in(
            &[bin.path().to_owned()],
            None,
            &items,
            None,
            Some(&progress),
        )
    };
    progress.cancel.store(true, Ordering::Relaxed);
    assert_eq!(purge().unwrap(), OpOutcome::Cancelled);
    assert!(folder.exists() && link.exists());
    progress.cancel.store(false, Ordering::Relaxed);
    assert_eq!(purge().unwrap(), OpOutcome::Done);
    assert!(keep.exists());
    assert!(!folder.exists() && !link.exists());
}

#[test]
fn listing_forgets_finder_removals_only_for_the_scanned_volume() {
    let home = temp();
    let external = temp();
    let state = temp();
    for dir in [home.path(), external.path()] {
        let file = dir.join("old");
        fs::write(&file, "x").unwrap();
        origins::save(state.path(), Path::new("/old"), &file).unwrap();
        fs::remove_file(file).unwrap();
    }
    list_in(&[home.path().to_owned()], Some(state.path()), &mut |_| true).unwrap();
    assert!(origins::previous(state.path(), home.path()).is_empty());
    assert_eq!(origins::previous(state.path(), external.path()).len(), 1);
}
