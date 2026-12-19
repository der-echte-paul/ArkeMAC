//! macOS support for the shared fallback shell.
use std::path::Path;
use std::process::Command;

use rust_i18n::t;

use crate::shell::{KnownFolder, Place, PlaceKind, ShellError};

pub(super) fn places(home: &Path) -> Vec<Place> {
    let mut places = vec![Place {
        label: home.file_name().map_or_else(
            || t!("place.profile").into_owned(),
            |name| name.to_string_lossy().into_owned(),
        ),
        path: home.to_owned(),
        kind: PlaceKind::Folder(KnownFolder::Profile),
    }];
    for (name, label, folder) in [
        ("Desktop", "place.desktop", KnownFolder::Desktop),
        ("Downloads", "place.downloads", KnownFolder::Downloads),
        ("Documents", "place.documents", KnownFolder::Documents),
        ("Pictures", "place.pictures", KnownFolder::Pictures),
        ("Music", "place.music", KnownFolder::Music),
        ("Movies", "place.videos", KnownFolder::Videos),
    ] {
        let path = home.join(name);
        if path.is_dir() {
            places.push(Place {
                label: t!(label).into_owned(),
                path,
                kind: PlaceKind::Folder(folder),
            });
        }
    }
    places.push(Place {
        label: "/".into(),
        path: "/".into(),
        kind: PlaceKind::Drive {
            remote: false,
            space: None,
        },
    });
    places
}

pub(super) fn open(path: &Path, select: bool) -> Result<(), ShellError> {
    let mut command = Command::new("/usr/bin/open");
    if select {
        command.arg("-R");
    }
    let output = command.arg("--").arg(std::path::absolute(path)?).output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        )
        .into());
    }
    Ok(())
}

pub(super) mod clipboard;
pub(super) mod file_ops;
pub(super) mod native;
