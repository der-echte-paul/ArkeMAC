//! macOS support for the shared fallback shell.
use std::path::Path;
use std::process::Command;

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
    places.push(Place {
        label: t!("place.applications").into_owned(),
        path: "/Applications".into(),
        kind: PlaceKind::Folder(KnownFolder::Applications),
    });
    for (name, label, folder) in [
        ("Desktop", "place.mac_desktop", KnownFolder::Desktop),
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
    places.extend(smb::places());
    places
}

pub(super) fn open(path: &Path, options: &[&str]) -> Result<(), ShellError> {
    let mut command = Command::new("/usr/bin/open");
    command.args(options);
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
pub(super) mod cloud;
pub(super) mod dates;
pub(super) mod file_ops;
pub(super) mod trash;
pub(super) mod native;
pub(crate) mod smb;
pub(crate) mod permissions;
#[cfg(arke_sparkle)]
pub(crate) mod sparkle;

/// Listing a parent is not consent to enumerate its protected children. Keep
/// this lexical: even resolving a symlink can contact an unmounted volume.
pub(crate) fn defer_probe(path: &Path) -> bool {
    defer_probe_in(path, &crate::platform::paths::home())
}

fn defer_probe_in(path: &Path, home: &Path) -> bool {
    if home.starts_with(path)
        || path.starts_with("/System")
        || path.starts_with("/Library")
        || path.starts_with("/private")
        || path == Path::new("/Volumes")
        || path.parent() == Some(Path::new("/Volumes"))
    {
        return true;
    }
    let Ok(relative) = path.strip_prefix(home) else {
        return false;
    };
    let Some(name) = relative.iter().next().and_then(|s| s.to_str()) else {
        return false;
    };
    // Once the user opens a folder, ordinary subfolders can be sized again.
    if relative.components().count() > 1 {
        return name.eq_ignore_ascii_case("Library");
    }
    [
        "Desktop",
        "Documents",
        "Downloads",
        "Pictures",
        "Music",
        "Movies",
        "Library",
        ".Trash",
    ]
    .iter()
    .any(|folder| name.eq_ignore_ascii_case(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_applications_is_a_removable_default_favorite() {
        let places = places(Path::new("/Users/test"));
        let mut settings = crate::settings::Settings::default();
        assert_eq!(settings.tiles(&places)[0], Path::new("/Applications"));
        settings.favorites = Some(Vec::new());
        assert!(settings.tiles(&places).is_empty());
    }

    #[test]
    fn mac_background_probes_leave_private_folders_alone() {
        let home = Path::new("/Users/test");
        for path in [
            "/",
            "/Users",
            "/Users/test",
            "/Users/test/Desktop",
            "/Users/test/documents",
            "/Users/test/Downloads",
            "/Users/test/Pictures",
            "/Users/test/Music",
            "/Users/test/Movies",
            "/Users/test/Library/Mail",
            "/Volumes/Backup",
            "/System/Volumes/Data",
        ] {
            assert!(defer_probe_in(Path::new(path), home), "{path}");
        }
        for path in [
            "/Users/test/Downloads/project",
            "/Users/test/dev",
            "/Users/test/Downloads-old",
            "/Users/test/dev/Desktop",
        ] {
            assert!(!defer_probe_in(Path::new(path), home), "{path}");
        }
    }
}
