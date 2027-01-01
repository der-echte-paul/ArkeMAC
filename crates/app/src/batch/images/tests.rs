// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::fs;

const SMALL: Size = Size {
    width: 8,
    height: 8,
    mode: Mode::Fit,
    shrink: true,
};

fn export(path: &Path) -> std::path::PathBuf {
    let saved = fs::read(path).unwrap();
    let rows = SMALL
        .preview(&[(path.to_owned(), false)], &HashSet::new())
        .unwrap();
    let row = &rows[0];
    assert!(!row.blocked && !row.name.is_empty(), "{path:?} {row:?}");
    let dest = path.with_file_name(&row.name);
    assert_eq!(path.extension(), dest.extension());
    SMALL.write(path, &row.name).unwrap();
    assert_eq!(fs::read(path).unwrap(), saved);
    dest
}

#[test]
fn vectors_remain_scalable_with_their_original_paths() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("illustration.svg");
    fs::write(&path,r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="16"><path d="M1 2L5 6"/></svg>"#).unwrap();
    let copy = export(&path);
    assert_eq!(input::open(&copy).unwrap().dims, (8, 4));
    let xml = fs::read_to_string(copy).unwrap();
    assert!(xml.contains(r#"viewBox="0 0 32 16""#));
    assert!(xml.contains(r#"<path d="M1 2L5 6"/>"#));
}

#[test]
fn animation_keeps_frames_timing_and_container() {
    let dir = tempfile::tempdir().unwrap();
    for (ext, bytes) in [
        (
            "webp",
            "UklGRoQAAABXRUJQVlA4WAoAAAACAAAADwAABwAAQU5JTQYAAAAAAAAAAwBBTk1GKAAAAAAAAAAAAA8AAAcAAGQAAAJWUDhMDwAAAC8PwAEABxD9j/4HIqL/AQBBTk1GKAAAAAAAAAAAAA8AAAcAAMgAAABWUDhMDwAAAC8PwAEABxDR//4HIqL/AQA=",
        ),
        (
            "gif",
            "R0lGODlhEAAIAIEAAP8AAAAAAAAAAAAAACH/C05FVFNDQVBFMi4wAwEDAAAh+QQACgAAACwAAAAAEAAIAAAIFQABCBxIsKDBgwgTKlzIsKHDhwgDAgAh+QQBFAABACwAAAAAEAAIAIEAAP8AAAAAAAAAAAAIFQABCBxIsKDBgwgTKlzIsKHDhwgDAgA7",
        ),
        (
            "png",
            "iVBORw0KGgoAAAANSUhEUgAAABAAAAAICAYAAADwdn+XAAAACGFjVEwAAAACAAAAA2qEwsoAAAAaZmNUTAAAAAAAAAAQAAAACAAAAAAAAAAAAGQD6AAAAazP8AAAABpJREFUeJxj/M/A8J+BAsBEieZRAyBg4A0AABl5Ag7O4btZAAAAGmZjVEwAAAABAAAAEAAAAAgAAAAAAAAAAADIA+gAAC8IV7MAAAAeZmRBVAAAAAJ4nGNkYPj/n4ECwESJ5lEDIGDgDQAAF3sCDtNp02cAAAAASUVORK5CYII=",
        ),
    ] {
        let path = dir.path().join(format!("frames.{ext}"));
        fs::write(&path, STANDARD.decode(bytes).unwrap()).unwrap();
        let copy = export(&path);
        let source = input::open(&copy).unwrap();
        assert_eq!(source.dims, (8, 4));
        let input::Pixels::Animation(frames, loops) = source.pixels else {
            panic!("lost animation in {ext}");
        };
        assert!(
            matches!(loops,image::metadata::LoopCount::Finite(n) if n.get()==3),
            "{ext}"
        );
        let frames = frames.collect_frames().unwrap();
        assert_eq!(frames.len(), 2);
        for (frame, delay, color) in [
            (&frames[0], 100, [255, 0, 0, 255]),
            (&frames[1], 200, [0, 0, 255, 255]),
        ] {
            let (n, d) = frame.delay().numer_denom_ms();
            assert_eq!(n, delay * d, "{ext}");
            // The filter can round a solid 255 channel down to 254.
            let pixel = frame.buffer().get_pixel(2, 2).0;
            assert!(
                pixel
                    .into_iter()
                    .zip(color)
                    .all(|(a, b)| a.abs_diff(b) <= 1),
                "{ext} {pixel:?}"
            );
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn mixed_photo_selection_cannot_convert_or_disguise_files() {
    let dir = tempfile::tempdir().unwrap();
    let targets: Vec<_> = [
        "x.HEIC", "y.heif", "z.AvIf", "q.jxl", "g.gif", "i.ico", "u.jfif", "a.png", "b.bmp",
        "m.tiff", "n.jpg", "w.webp", "j.jpeg", "f.tif",
    ]
    .map(|file| (dir.path().join(file), false))
    .into();
    assert!(crate::batch::pictures(&targets));
    assert!(!crate::batch::pictures(&[(
        dir.path().join("hello.txt"),
        false
    )]));
    fs::write(&targets[0].0, STANDARD.decode(AVIF).unwrap()).unwrap();
    fs::write(&targets[2].0, STANDARD.decode(HEIC).unwrap()).unwrap();
    assert!(input::open(&targets[0].0).is_err());
    assert!(input::open(&targets[2].0).is_err());
    assert!(SMALL.write(&targets[0].0, "x (8x6).png").is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[cfg(target_os = "macos")]
#[test]
fn imageio_writes_only_matching_formats() {
    let dir = tempfile::tempdir().unwrap();
    for (ext, data, brand, dims) in [
        ("HEIC", HEIC, "heic", (8, 8)),
        ("heif", HEIC, "heic", (8, 8)),
        ("AvIf", AVIF, "avif", (8, 6)),
    ] {
        let path = dir.path().join(format!("photo.{ext}"));
        fs::write(&path, STANDARD.decode(data).unwrap()).unwrap();
        if !output::writable(&path) {
            assert!(SMALL.preview(&[(path, false)], &HashSet::new()).unwrap()[0].blocked);
            continue;
        }
        let copy = export(&path);
        assert_eq!(
            &fs::read(&copy).unwrap()[4..12],
            format!("ftyp{brand}").as_bytes()
        );
        assert_eq!(input::open(&copy).unwrap().dims, dims);
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn no_encoder_means_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.jxl");
    fs::write(
        &path,
        STANDARD
            .decode("/wpYMLASCAgQAGgASxiLFQDUijEYpwtIANBK0QDASODfD0uD9gc=")
            .unwrap(),
    )
    .unwrap();
    if output::writable(&path) {
        return;
    }
    let rows = SMALL
        .preview(&[(path.clone(), false)], &HashSet::new())
        .unwrap();
    assert!(rows[0].blocked && rows[0].name.is_empty());
    assert!(SMALL.write(&path, "photo (8x6).jxl").is_err());
    assert!(SMALL.write(&path, "photo (8x6).png").is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

// Small synthetic stills from the Photo Viewer format checks.
#[cfg(any(windows, target_os = "macos"))]
const HEIC: &str = "AAAAJGZ0eXBoZWljAAAAAG1pZjFNaVBybWlhZk1pSEJoZWljAAABhW1ldGEAAAAAAAAAIWhkbHIAAAAAAAAAAHBpY3QAAAAAAAAAAAAAAAAAAAAAJGRpbmYAAAAcZHJlZgAAAAAAAAABAAAADHVybCAAAAABAAAADnBpdG0AAAAAAAEAAAAjaWluZgAAAAAAAQAAABVpbmZlAgAAAAABAABodmMxAAAAAOVpcHJwAAAAxGlwY28AAAATY29scm5jbHgAAgACAAaAAAAADGNsbGkAywBAAAAAFGlzcGUAAAAAAAAAQAAAAEAAAAAJaXJvdAAAAAAQcGl4aQAAAAADCAgIAAAAcGh2Y0MBA3AAAACwAAAAAAAe8AD8/fj4AAALA6AAAQAXQAEMAf//A3AAAAMAsAAAAwAAAwAecCShAAEAIkIBAQNwAAADALAAAAMAAAMAHqAUIEHBj4h7kWVTcCAgYAiiAAEACUQBwGFyyEBTJAAAABlpcG1hAAAAAAAAAAEAAQaBAgMFhoQAAAAeaWxvYwAAAABEAAABAAEAAAABAAABuQAAAC8AAAABbWRhdAAAAAAAAAA/AAAAKygBr6L2RsV1bdAv/9+Uf/6H04z3ET//yzB//VaP/PNP6f/QPm4HCZjiqPw=";
#[cfg(any(windows, target_os = "macos"))]
const AVIF: &str = "AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUEAAADybWV0YQAAAAAAAAAoaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAGxpYmF2aWYAAAAADnBpdG0AAAAAAAEAAAAeaWxvYwAAAABEAAABAAEAAAABAAABGgAAACIAAAAoaWluZgAAAAAAAQAAABppbmZlAgAAAAABAABhdjAxQ29sb3IAAAAAamlwcnAAAABLaXBjbwAAABRpc3BlAAAAAAAAABAAAAAMAAAAEHBpeGkAAAAAAwgICAAAAAxhdjFDgSAAAAAAABNjb2xybmNseAACAAIAAIAAAAAXaXBtYQAAAAAAAAABAAEEAQKDBAAAACptZGF0EgAKCDgM/thAgIAkMhQQAAAAFLm4wN/TRReKCcSo5Ou3Yw==";
