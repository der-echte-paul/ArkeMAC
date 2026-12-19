//! File Provider availability. A materialized directory only guarantees a listing.
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arke_core::entry::{CloudSync, is_dataless};

unsafe extern "C" {
    fn arke_disable_materialization() -> bool;
}

pub(crate) fn is_cloud(dir: &Path) -> bool {
    // Resolve shortcuts such as ~/OneDrive on the scan worker.
    dir.canonicalize()
        .is_ok_and(|path| in_provider(&path, &arke_platform::paths::home()))
}

fn in_provider(path: &Path, home: &Path) -> bool {
    ["Library/CloudStorage", "Library/Mobile Documents"]
        .iter()
        .any(|root| {
            path.strip_prefix(home.join(root))
                .is_ok_and(|rest| rest.components().next().is_some())
        })
}

pub(crate) fn folder_states(dir: &Path, items: &[(Arc<str>, bool)]) -> Vec<(Arc<str>, CloudSync)> {
    // SAFETY: this changes only the dedicated cloud-items thread. Fail closed if
    // the kernel can't prevent downloads during a race with eviction.
    if !items.iter().any(|(_, folder)| *folder) || !unsafe { arke_disable_materialization() } {
        return Vec::new();
    }
    // A symlink below a remembered cloud root may lead outside it.
    if !is_cloud(dir) {
        return Vec::new();
    }
    let Ok(parent) = dir.metadata() else {
        return Vec::new();
    };
    let deadline = Instant::now() + Duration::from_millis(500);
    items
        .iter()
        .filter(|(_, folder)| *folder)
        .filter_map(|(name, _)| {
            let end = deadline.min(Instant::now() + Duration::from_millis(200));
            let state = inspect(&dir.join(name.as_ref()), parent.dev(), &mut 16_384, 32, end)?;
            Some((Arc::clone(name), state))
        })
        .collect()
}

// Bound both deep and wide trees. Never follow links, cross volumes or open files.
// An incomplete walk cannot establish that a folder is available offline.
fn inspect(
    path: &Path,
    device: u64,
    remaining: &mut usize,
    depth: usize,
    deadline: Instant,
) -> Option<CloudSync> {
    if depth == 0 || Instant::now() >= deadline {
        return None;
    }
    *remaining = remaining.checked_sub(1)?;
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.dev() != device || meta.is_symlink() {
        return None;
    }
    if is_dataless(&meta) {
        return Some(CloudSync::OnlineOnly);
    }
    if meta.is_dir() {
        for child in fs::read_dir(path).ok()? {
            let child = child.ok()?;
            if child.file_type().ok()?.is_symlink() {
                continue;
            }
            if inspect(&child.path(), device, remaining, depth - 1, deadline)?
                == CloudSync::OnlineOnly
            {
                return Some(CloudSync::OnlineOnly);
            }
        }
    }
    Some(CloudSync::Local)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_provider_descendants_get_local_badges() {
        let home = Path::new("/Users/test");
        for path in [
            "Library/CloudStorage/OneDrive-Personal",
            "Library/CloudStorage/Dropbox/sub",
            "Library/Mobile Documents/com~apple~CloudDocs",
        ] {
            assert!(in_provider(&home.join(path), home));
        }
        for path in [
            "Library/CloudStorage",
            "Library/CloudStorage2/foo",
            "OneDrive",
            "/Volumes/USB",
        ] {
            assert!(!in_provider(&home.join(path), home));
        }
    }

    #[test]
    fn only_complete_walks_confirm_local_availability() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::create_dir(dir.join("nested")).unwrap();
        fs::write(dir.join("nested/file"), []).unwrap();
        std::os::unix::fs::symlink(dir, dir.join("loop")).unwrap();
        let dev = dir.metadata().unwrap().dev();
        let end = Instant::now() + Duration::from_secs(2);
        assert_eq!(inspect(dir, dev, &mut 3, 4, end), Some(CloudSync::Local));
        assert_eq!(inspect(dir, dev, &mut 2, 4, end), None);
        assert_eq!(inspect(dir, dev, &mut 3, 2, end), None);
        assert_eq!(inspect(&dir.join("loop"), dev, &mut 3, 4, end), None);
    }
}
