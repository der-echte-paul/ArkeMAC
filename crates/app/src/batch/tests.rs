// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

use super::rename::Scope;
use super::*;
use image::{DynamicImage, GenericImageView};
use std::fs;

fn files(names: &[&str]) -> (tempfile::TempDir, Vec<Target>) {
    let tmp = tempfile::tempdir().unwrap();
    let targets = names
        .iter()
        .map(|name| {
            let p = tmp.path().join(name);
            fs::write(&p, b"original").unwrap();
            (p, false)
        })
        .collect();
    (tmp, targets)
}
fn names(r: &Rules, t: &[Target]) -> Vec<String> {
    r.preview(t, &HashSet::new())
        .unwrap()
        .into_iter()
        .map(|row| {
            assert!(!row.blocked, "{row:?}");
            row.name
        })
        .collect()
}

#[test]
fn literal_replacements_preserve_dollars_and_extensions() {
    let (_tmp, t) = files(&["A.a.A", "B.txt", ".archive"]);
    let mut r = Rules {
        find: "a".into(),
        replace: "$1".into(),
        ..Rules::default()
    };
    assert_eq!(names(&r, &t), ["$1.$1.A", "", ".$1rchive"]);
    r.first_only = true;
    assert_eq!(names(&r, &t)[0], "$1.a.A");
    r.sensitive = true;
    assert_eq!(names(&r, &t)[0], "A.$1.A");
    r.scope = Scope::Extension;
    r.sensitive = false;
    assert_eq!(names(&r, &t), ["A.a.$1", "", ""]);
    r.replace.clear();
    assert_eq!(names(&r, &t)[0], "A.a");
}

#[test]
fn regex_groups_number_only_included_matches_in_display_order() {
    let (_tmp, t) = files(&["May-23.png", "no.png", "May-18.png", "May-12.png"]);
    let mut r = Rules {
        find: r"^(May)-(\d+)$".into(),
        replace: "$2-$1".into(),
        regex: true,
        number: true,
        ..Rules::default()
    };
    let rows = r.preview(&t, &HashSet::from([2])).unwrap();
    assert_eq!(rows[0].name, "23-May (1).png");
    assert_eq!(rows[3].name, "12-May (2).png");
    assert_eq!(rows[2], Row::default());
    r.find = "(".into();
    assert!(r.preview(&t, &HashSet::new()).is_err());
}

#[test]
fn blocks_invalid_names_duplicate_results_and_late_collisions() {
    let (tmp, t) = files(&["a-1.jpg", "a-2.jpg"]);
    let mut r = Rules {
        find: "-.".into(),
        regex: true,
        ..Rules::default()
    };
    assert!(
        r.preview(&t, &HashSet::new())
            .unwrap()
            .iter()
            .all(|row| row.blocked)
    );
    let skip = HashSet::from([1]);
    assert!(!r.preview(&t, &skip).unwrap()[0].blocked);
    fs::write(tmp.path().join("a.jpg"), b"claimed").unwrap();
    assert!(r.preview(&t, &skip).unwrap()[0].blocked);
    r.replace = "/bad".into();
    assert!(r.preview(&t, &skip).unwrap()[0].blocked);
    assert_eq!(fs::read(&t[0].0).unwrap(), b"original");
}

#[test]
fn fit_crop_stretch_and_shrink_do_not_confuse_aspect_ratio() {
    let mut s = Size {
        width: 200,
        height: 200,
        mode: Mode::Fit,
        shrink: true,
    };
    assert_eq!(s.dimensions((400, 100)), (200, 50));
    assert_eq!(s.dimensions((40, 10)), (40, 10));
    s.mode = Mode::Fill;
    assert_eq!(s.dimensions((400, 100)), (100, 100));
    s.mode = Mode::Stretch;
    assert_eq!(s.dimensions((400, 100)), (200, 100));
    s.shrink = false;
    assert_eq!(s.dimensions((40, 10)), (200, 200));
    s.width = 0;
    assert!(!s.valid());
}

#[test]
fn real_resized_copies_keep_originals_and_never_clobber() {
    let (_dir, t) = files(&[
        "photo.png",
        "photo.jpg",
        "photo.webp",
        "photo.bmp",
        "photo.tiff",
    ]);
    let s = Size {
        width: 12,
        height: 10,
        mode: Mode::Fit,
        shrink: true,
    };
    for (p, _) in &t {
        DynamicImage::new_rgb8(48, 24).save(p).unwrap();
    }
    let rows = s.preview(&t, &HashSet::new()).unwrap();
    for ((p, _), row) in t.iter().zip(&rows) {
        let original = fs::read(p).unwrap();
        assert!(!row.blocked, "{row:?}");
        s.write(p, &row.name).unwrap();
        assert_eq!(
            image::open(p.with_file_name(&row.name))
                .unwrap()
                .dimensions(),
            (12, 6)
        );
        assert_eq!(fs::read(p).unwrap(), original);
        fs::write(p.with_file_name(&row.name), b"other").unwrap();
        assert!(s.write(p, &row.name).is_err());
        assert_eq!(fs::read(p.with_file_name(&row.name)).unwrap(), b"other");
    }
    assert!(
        s.preview(&t, &HashSet::new())
            .unwrap()
            .iter()
            .all(|r| r.blocked)
    );
}

#[test]
fn casing_preserves_extension_and_may_apply_to_it_alone() {
    let (_tmp, t) = files(&["Café.TXT"]);
    let mut r = Rules {
        case: rename::LetterCase::Upper,
        ..Rules::default()
    };
    assert_eq!(names(&r, &t), ["CAFÉ.TXT"]);
    r.case = rename::LetterCase::Lower;
    r.scope = Scope::Extension;
    assert_eq!(names(&r, &t), ["Café.txt"]);
}

#[cfg(target_os = "macos")]
#[test]
fn native_batch_rename_undo_restores_both_originals() {
    use crate::platform::SystemShell;
    use crate::shell::{OpOutcome, Shell};
    let (tmp, t) = files(&["vacation-1.jpg", "vacation-2.jpg"]);
    let rule = Rules {
        find: "vacation".into(),
        replace: "Reise".into(),
        ..Rules::default()
    };
    let items = t
        .iter()
        .zip(names(&rule, &t))
        .map(|((p, _), name)| (p.clone(), name))
        .collect();
    let (result, undo) = SystemShell.file_op_undoable(&FileOp::RenameMany { items }, None);
    assert_eq!(result.unwrap(), OpOutcome::Done);
    for i in [1, 2] {
        assert_eq!(
            fs::read(tmp.path().join(format!("Reise-{i}.jpg"))).unwrap(),
            b"original"
        );
    }
    SystemShell.undo(&undo.unwrap(), None).unwrap();
    for (p, _) in &t {
        assert_eq!(fs::read(p).unwrap(), b"original");
    }
}

#[test]
fn crop_keeps_the_center_and_png_alpha_and_rejects_bad_files() {
    let (_tmp, t) = files(&["cut.png", "broken.png"]);
    let p = &t[0].0;
    let mut image = image::RgbaImage::new(8, 4);
    for (x, _, pixel) in image.enumerate_pixels_mut() {
        *pixel = image::Rgba([u8::try_from(x).unwrap(), 100, 200, 125]);
    }
    image.save(p).unwrap();
    let s = Size {
        width: 4,
        height: 4,
        mode: Mode::Fill,
        shrink: true,
    };
    let rows = s.preview(&t, &HashSet::new()).unwrap();
    assert!(rows[1].blocked);
    s.write(p, &rows[0].name).unwrap();
    let copy = image::open(p.with_file_name(&rows[0].name)).unwrap();
    assert_eq!(copy.dimensions(), (4, 4));
    assert_eq!(copy.get_pixel(0, 0).0, [2, 100, 200, 125]);
    assert_eq!(copy.get_pixel(3, 3).0, [5, 100, 200, 125]);
}
